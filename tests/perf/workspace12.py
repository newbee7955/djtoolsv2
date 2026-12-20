"""Input through real window messages, in the harness's private desktop and profile."""

import ctypes as c
import json
import sys
import time
from pathlib import Path

from rail12 import drag, message, mouse
from run import demo, expect, find, fn, u, w, wait
from tabs import (
    children,
    control,
    parent,
    pid,
    ping,
    send,
    shot,
    showing,
    title,
)


def exercise(start, job, root, profile, win, core, samples):
    main = win()
    assert u.GetDpiForWindow(main) == 96
    apps = json.loads((root / "native-v1/apps.json").read_bytes())
    ids = sorted(apps, key=lambda s: apps[s]["current"]["order"])

    def op(n):
        expect(u.PostMessageW(main, 0x111, n, 0))

    def open_tab(app):
        op(1001 + ids.index(app) * 10)

    def visible(app):
        return next(
            (
                h
                for name, h in children(main).items()
                if apps[app]["current"]["title"] in name and showing(h)
            ),
            None,
        )

    def ready(app):
        wait(lambda: visible(app), "missing " + app, 45)
        ping(visible(app))
        return visible(app)

    def capture(name):
        time.sleep(0.32)
        shot(main, name)

    def label(i):
        return title(control(main, 300 + i * 2))

    def only_one_view():
        return sum(bool(showing(h)) for h in children(main).values()) == 1

    wait(lambda: showing(control(main, 100)), "rail")
    capture("home")
    one, two, three = "file-workspace", "dev-toys", "settings"
    # Withhold a signed manifest from ONLY the temporary, installed instance.
    v = apps[one]["current"]["version"]
    index = root / "native-v1/apps" / one / v / "index.sig"
    withheld = index.with_suffix(".fixture")
    assert not withheld.exists() and root in index.parents
    index.rename(withheld)
    try:
        open_tab(one)
        wait(lambda: showing(control(main, 20)), "no retry control", 10)
        assert showing(control(main, 21)) and not children(main)
        capture("failure")
        op(21)
        dlg = lambda: find("Doujiao2.Prompt", None)
        wait(dlg, "open diagnostic")
        shot(dlg(), "failure-detail")
        message(dlg(), 0x100, 27, 1)
        wait(lambda: not dlg(), "Esc dismiss diagnostic")
    finally:
        withheld.rename(index)
    op(20)
    open_tab(one)
    open_tab(one)
    view = ready(one)
    assert len(children(main)) == 1 and label(0) == apps[one]["current"]["title"]
    print("failure and detail action, retry, no duplicates PASS", flush=True)
    open_tab(two)
    open_tab(one)
    wait(lambda: len(children(main)) == 2, "second opens in background", 40)
    time.sleep(0.5)
    assert visible(one) == view and only_one_view(), "late registration stole focus"
    open_tab(three)
    other = ready(three)
    capture("opened")
    assert len(children(main)) == 3 and only_one_view()
    print("completed background tab never takes focus PASS", flush=True)
    tab = control(main, 300)
    drag(tab, 48, 13, 535, 13)
    wait(lambda: label(2) == apps[one]["current"]["title"], "move right")
    assert visible(one) == view
    drag(control(main, 304), 45, 14, -348, 16)
    wait(lambda: label(0) == apps[one]["current"]["title"], "move left")
    assert visible(one) == view
    capture("reordered")
    drag(control(main, 300), 52, 15, 176, 162)
    wait(lambda: parent(view) != main and showing(view), "drag out")
    frame = parent(view)
    assert find("Doujiao2.Floating." + profile, title(frame)) == frame
    ping(frame)
    shot(frame, "dragged")
    before = pid(view)
    origin = w.POINT(435, 21)
    fn(u, "ClientToScreen", w.BOOL, w.HWND, c.POINTER(w.POINT))(main, c.byref(origin))
    fn(u, "ScreenToClient", w.BOOL, w.HWND, c.POINTER(w.POINT))(frame, c.byref(origin))
    mouse(frame, 0x201, 180, 20, True)
    message(frame, 0x202, 0, ((origin.y & 65535) << 16) | (origin.x & 65535))
    wait(lambda: parent(view) == main and visible(one) == view, "drag back")
    assert (
        not u.IsWindow(frame)
        and pid(view) == before
        and label(0) == apps[one]["current"]["title"]
    )
    print("tab reorder both ways, dragging out and docking same view PASS", flush=True)
    mouse(control(main, 302), 0x208, 30, 12)
    wait(lambda: len(children(main)) == 2, "middle close")
    assert visible(one) == view
    wait(
        lambda: label(1) == apps[three]["current"]["title"],
        "closed tab removed from bar",
    )
    op(1001 + ids.index(three) * 10)
    assert ready(three) == other
    print("middle click only closes target PASS", flush=True)
    for app in [
        "markdown-editor",
        "time-album",
        "samba-manager",
        "dev-toys",
        "video-downloader",
        "lan-transfer",
        "clipboard-history",
    ]:
        open_tab(app)
        ready(app)
    wait(lambda: showing(control(main, 24)), "overflow")
    capture("overflow")
    assert not control(main, 300)
    prev = control(main, 22)
    for _ in range(6):
        send(prev, 0xF5, 0, 0)
        time.sleep(0.10)
    wait(lambda: showing(control(main, 300)), "back to first")
    assert visible("clipboard-history")
    capture("scrolled")
    # WM_MOUSEWHEEL over the label. Positions in this message are screen pixels.
    pt = w.POINT(290, 22)
    fn(u, "ClientToScreen", w.BOOL, w.HWND, c.POINTER(w.POINT))(main, c.byref(pt))
    message(
        control(main, 300),
        0x20A,
        (-120 & 65535) << 16,
        ((pt.y & 65535) << 16) | (pt.x & 65535),
    )
    wait(lambda: not control(main, 300), "wheel")
    print("overflow, backward, wheel retain active content PASS", flush=True)

    def option(tab, index):
        mouse(control(main, tab), 0x205, 20, 16)
        wait(lambda: find("#32768", None), "tab context menu")
        menu = find("#32768", None)
        for _ in range(index + 1):
            message(menu, 0x100, 40, 1)
        shot(menu, "menu-" + str(index))
        message(menu, 0x100, 13, 1)
        wait(lambda: not find("#32768", None), "context dismissed")

    send(control(main, 22), 0xF5, 0, 0)
    wait(lambda: showing(control(main, 300)), "first tab visible")
    op(24)
    wait(lambda: find("#32768", None), "overflow menu")
    menu = find("#32768", None)
    message(menu, 0x100, 40, 1)
    message(menu, 0x100, 13, 1)
    wait(lambda: visible(one), "overflow first tab")
    option(304, 2)
    wait(lambda: len(children(main)) == 3 and not control(main, 306), "close right")
    option(302, 1)
    wait(lambda: len(children(main)) == 1 and not control(main, 302), "close others")
    wait(lambda: visible(three) == other, "remaining settings view shown", 5)
    option(300, 3)
    wait(lambda: len(children(main)) == 0 and not control(main, 300), "close all")
    print("list and context close right, other, all PASS", flush=True)


if __name__ == "__main__":
    Path(sys.argv[3]).mkdir(parents=True, exist_ok=True)
    demo(
        Path(sys.argv[1]).resolve(strict=True),
        [],
        scenario=exercise,
        launch_args=("--center",),
    )
