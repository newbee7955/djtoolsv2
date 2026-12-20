"""Check the native plugin center, API 2 continuation and safe idle on a private desktop."""

import argparse
import ctypes as c
import json
import os
import sys
import time
from pathlib import Path

from PIL import Image
from run import B, H, demo, expect, find, fn, u, w, wait
from tabs import children, control, parent, pid, ping, send, shot, showing, title


def inspect_menu(main, row_id, name, select=None):
    """Inspect the actual owner-drawn Win32 popup, scoped to the private desktop."""
    button = control(main, row_id)
    assert showing(button) and title(button) == "更多操作"
    expect(u.PostMessageW(button, 0xF5, 0, 0))  # BM_CLICK
    wait(lambda: find("#32768", None), "open plugin menu", 5)
    popup = find("#32768", None)
    assert pid(popup) == pid(main)
    try:
        menu = send(popup, 0x1E1, 0, 0)  # MN_GETHMENU
        count = fn(u, "GetMenuItemCount", c.c_int, H)(menu)
        assert count > 0
        item = fn(u, "GetMenuItemID", w.UINT, H, c.c_int)
        actions = [item(menu, i) for i in range(count)]
        shot(popup, name)
        if select is not None:
            assert select in actions and select in (3, 6, 8)
            for _ in range(actions.index(select) + 1):
                expect(u.PostMessageW(popup, 0x100, 40, 1))
            expect(u.PostMessageW(popup, 0x100, 13, 1))
        return actions
    finally:
        if select is None:
            expect(u.PostMessageW(popup, 0x100, 27, 1))
        wait(lambda: not find("#32768", None), "dismiss plugin menu", 5)


def scenario(start, job, root, profile, win, core, screens):
    assert (
        profile.startswith("perf-")
        and root == Path(os.environ["LOCALAPPDATA"]) / "Doujiao2" / "profiles" / profile
    )
    main = win()
    assert u.GetDpiForWindow(main) == 96
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1420, 870, 0x14))
    apps = json.loads((root / "native-v1/apps.json").read_bytes())
    ids = sorted(apps, key=lambda x: apps[x]["current"]["order"])
    assert len(ids) == 16

    def message(i):
        expect(u.PostMessageW(main, 0x111, i, 0))

    def row(name, action=1):
        return 1000 + 10 * ids.index(name) + action

    def choose(name):
        message(row(name))

        def active():
            return next(
                (
                    h
                    for text, h in children(main).items()
                    if apps[name]["current"]["title"] in text
                    and parent(h) == main
                    and showing(h)
                ),
                None,
            )

        wait(active, name, 30)
        h = active()
        ping(h)
        return h

    def capture(h, name, pause=0.4):
        time.sleep(pause)
        ping(h)
        shot(h, name)
        with Image.open(screens / (name + ".png")) as picture:
            return picture.convert("L")

    def marker(im):
        left = im.crop((210, 230, 640, im.height - 30))
        data = left.tobytes()
        return max(
            sum(value < 135 for value in data[i : i + left.width])
            for i in range(0, len(data), left.width)
        )

    def wheel(h, ticks, unit=120):
        pt = w.POINT(548, 459)
        expect(fn(u, "ClientToScreen", B, H, c.POINTER(w.POINT))(h, c.byref(pt)))
        expect(u.PostMessageW(h, 0x200, 0, (459 << 16) | 548))
        for _ in range(abs(ticks)):
            expect(
                u.PostMessageW(
                    h,
                    0x20A,
                    ((unit if ticks > 0 else -unit) & 65535) << 16,
                    (pt.y << 16) | (pt.x & 65535),
                )
            )
            time.sleep(0.067)

    documents = root / "documents"
    documents.mkdir(exist_ok=True)
    assert len(list(documents.iterdir())) == 120
    for i in range(406):
        (documents / f"document-{i:04}.md").write_text("# synthetic", encoding="utf8")
    (documents / ("龥" + "█" * 22 + ".md")).write_text("# last", encoding="utf8")
    bar = control(main, 27)
    assert bar and showing(bar)
    position = fn(u, "GetScrollPos", c.c_int, H, c.c_int)
    assert position(bar, 2) == 0
    wheel(main, -2)
    wait(lambda: position(bar, 2) == 2, "center wheel")
    expect(u.PostMessageW(main, 0x100, 34, 1))
    wait(lambda: position(bar, 2) > 2, "center PgDn")
    expect(u.PostMessageW(main, 0x115, 7, bar))
    wait(lambda: showing(control(main, row(ids[-1]))), "bottom row")
    capture(main, "bottom")
    expect(u.PostMessageW(main, 0x115, 6, bar))
    wait(lambda: position(bar, 2) == 0, "top")
    print("Center wheel, keyboard and thumb endpoints PASS", flush=True)
    name = "file-workspace"
    files = choose(name)
    before = pid(files)
    first = marker(capture(files, "first", 1))
    assert first < 140
    for _ in range(18):
        wheel(files, -9, 2400)
        last = marker(capture(files, "last"))
        if last > first + 115:
            break
    assert last > first + 115, (last, first)
    print("527 files across 3 batches PASS", first, last, flush=True)
    message(11)
    menu_id = row(name, 7)
    wait(lambda: showing(control(main, menu_id)), "workspace menu")
    capture(main, "awake", 0.5)
    assert 6 in inspect_menu(main, menu_id, "awake-menu", select=6)
    capture(main, "rest", 1.5)
    assert 6 not in inspect_menu(main, menu_id, "rest-menu")
    assert not showing(files) and u.IsWindow(files)
    assert choose(name) == files and pid(files) == before
    assert marker(capture(files, "resumed", 0.8)) > first + 115
    message(12)
    wait(lambda: parent(files) != main and showing(files), "float")
    message(11)
    capture(main, "floating")
    assert 6 not in inspect_menu(main, menu_id, "floating-menu")
    message(row(name, 6))
    assert showing(files) and pid(files) == before
    expect(u.PostMessageW(parent(files), 0x111, 13, 0))
    wait(lambda: parent(files) == main and showing(files), "dock", 8)
    assert marker(capture(files, "docked", 0.8)) > first + 115
    other = choose("settings")
    assert pid(other) != before
    capture(main, "settings", 1.0)
    message(14)  # The active tab's regular close command.
    time.sleep(0.8)
    if u.IsWindow(other):
        capture(main, "closing")
    wait(lambda: not u.IsWindow(other), "close separate renderer", 12)
    assert choose(name) == files and pid(files) == before
    assert marker(capture(files, "intact", 0.8)) > first + 115
    print(
        "Restore position, floating protection and independent window lifetimes PASS",
        flush=True,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    args = parser.parse_args()
    screens = args.screens.resolve()
    screens.mkdir(exist_ok=True, parents=True)
    sys.argv[:] = [sys.argv[0], str(args.core), "--screens", str(screens)]
    demo(args.core.resolve(strict=True), [], screens, scenario, ("--center",))
