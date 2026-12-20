"""Run with python tests/perf/rail12.py path/to/dj-core.exe [--navigation|--full screenshot-dir].
--navigation stops after restart, for packages with legacy manifests.
Only the synthetic profile and private desktop created by run.demo are used.
No global input injection, mouse movement, clipboard or shared browser.
"""

import ctypes as c
import json
import sys
import time
from pathlib import Path

from run import B, H, demo, expect, find, fn, u, w, wait
from tabs import box, children, control, parent, ping, point, shot, showing, type_in

resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
post = fn(u, "PostMessageW", B, H, w.UINT, w.WPARAM, w.LPARAM)
dpi = fn(u, "GetDpiForWindow", w.UINT, H)


def message(hwnd, msg, param=0, data=0):
    expect(post(hwnd, msg, param, data))
    time.sleep(0.055)


def mouse(hwnd, msg, x, y, held=False):
    scale = dpi(hwnd) / 96
    message(hwnd, msg, int(held), (round(y * scale) << 16) | round(x * scale))


def drag(hwnd, x, y, dest_x, dest_y):
    mouse(hwnd, 0x200, x, y)
    mouse(hwnd, 0x201, x, y, True)
    mouse(hwnd, 0x200, (x + dest_x) / 2, (y + dest_y) / 2, True)
    mouse(hwnd, 0x200, dest_x, dest_y, True)
    mouse(hwnd, 0x202, dest_x, dest_y)
    ping(hwnd)


def scenario(start, job, root, profile, win, core, samples):
    state = root / "rail.json"
    catalog = root / "native-v1/apps.json"
    rows = sorted(
        (slot["current"] for slot in json.loads(catalog.read_bytes()).values()),
        key=lambda app: app["order"],
    )
    ids = [app["id"] for app in rows if app["id"] != "settings"]
    titles = {app["id"]: app["title"] for app in rows}
    assert len(ids) >= 3

    def prefs():
        return json.loads(state.read_bytes()) if state.exists() else {}

    def shell():
        wait(lambda: win() and showing(win()) and control(win(), 100), "navigation", 30)
        main = win()
        scale = dpi(main) / 96
        expect(resize(main, 0, 0, 0, round(1270 * scale), round(800 * scale), 0x16))
        time.sleep(0.35)
        ping(main)
        return main, control(main, 100)

    def has_width(n):
        return abs(box(bar)[0] - n * dpi(bar) / 96) < 2

    def panel():
        return find("Doujiao2.Rail", "快捷启动")

    def command(number):
        message(main, 0x111, number)

    def visible(app):
        return next(
            (
                h
                for name, h in children(main).items()
                if titles[app] in name and showing(h) and parent(h) == main
            ),
            None,
        )

    def search(query, app, popup=True):
        owner = bar
        if popup:
            command(25)
            wait(lambda: panel() and showing(panel()), "open palette")
            owner = panel()
        edit = control(owner, 101)
        assert edit and showing(edit)
        type_in(edit, query)
        if query == "外观与主题":
            shot(owner, "rail-action-search")
        message(edit, 0x100, 13, 1)
        if popup:
            wait(lambda: not showing(panel()), "palette dismissal")
        wait(lambda: visible(app), "search " + query, 50)
        ping(visible(app))
        print("PASS", repr(query), app, flush=True)

    main, bar = shell()
    wait(lambda: has_width(208), "initial width")
    shot(main, "rail-main")
    shot(bar, "rail-expanded")
    assert not children(main)
    # Default logical layout has two 30 px headers, then 42 px rows.
    top = 94 + 2 * 30
    first = top + 21
    drag(bar, 60, first + 42, 60, top + 4)
    reordered = [ids[1], ids[0], *ids[2:]]
    wait(lambda: prefs().get("order") == reordered, "same-section reorder")
    drag(bar, 60, first, 60, 117)
    wait(lambda: prefs()["pinned"] == [ids[1]], "pin via drag")
    drag(bar, 60, 145, 60, top + 42 + 36)
    wait(lambda: prefs()["pinned"] == [] and prefs()["order"] == ids, "unpin via drag")
    assert not children(main) and not prefs()["recent"]
    print("PASS reorder, cross-section drag, no click on release", flush=True)

    # TrackPopupMenu runs a nested modal loop. Send keys to its popup HWND.
    def menu(index, y=first):
        mouse(bar, 0x205, 60, y)
        wait(lambda: find("#32768", None), "native navigation menu", 5)
        popup = find("#32768", None)
        shot(popup, "rail-menu")
        message(popup, 0x100, 40, 1)
        shot(popup, "rail-selected")
        for _ in range(index):
            message(popup, 0x100, 40, 1)
        message(popup, 0x100, 13, 1)
        wait(lambda: not find("#32768", None), "dismiss menu", 5)

    menu(0)
    wait(lambda: prefs()["pinned"] == [ids[0]], "context pin", 5)
    menu(0, 145)
    wait(lambda: prefs()["pinned"] == [], "context unpin", 5)
    menu(1)
    wait(lambda: prefs()["order"] == ids, "restore default", 5)
    print("PASS context pin/unpin/reset", flush=True)

    # A short window requires timer-driven scrolling to reach the last entry.
    scale = dpi(main) / 96
    expect(resize(main, 0, 0, 0, round(1024 * scale), round(550 * scale), 0x16))
    time.sleep(0.4)
    edge = round(box(bar)[1] / scale) - 102
    mouse(bar, 0x201, 60, first, True)
    mouse(bar, 0x200, 60, edge, True)
    time.sleep(1.7)
    shot(bar, "rail-drag-end")
    mouse(bar, 0x202, 60, edge)
    wait(lambda: prefs()["order"][-1] == ids[0], "edge-scroll drag", 6)
    assert not children(main)
    menu(1)
    wait(lambda: prefs()["order"] == ids, "reset after edge drag", 6)
    print("PASS edge scroll in small window", flush=True)
    main, bar = shell()
    drag(bar, 60, first + 42, 60, 117)
    drag(bar, 205, 210, 264, 210)
    wait(lambda: has_width(264) and abs(prefs()["width"] - 264) < 2, "resize")
    command(26)
    wait(lambda: has_width(56) and prefs()["collapsed"], "collapse")
    mouse(bar, 0x200, 26, 128)
    time.sleep(0.8)
    tip = find("Doujiao2.Rail", "导航提示")
    assert tip
    print(
        "PASS collapsed hint"
        if showing(tip)
        else "UNVERIFIED hover (private desktop has no physical cursor)",
        flush=True,
    )
    mouse(bar, 0x2A3, 0, 0)
    wait(lambda: not showing(tip), "dismiss tooltip")
    shot(bar, "rail-collapsed")
    point(bar, 25, 67)
    wait(lambda: showing(panel()), "collapsed search")
    time.sleep(0.3)
    shot(panel(), "rail-palette")
    message(control(panel(), 101), 0x100, 27, 1)
    wait(lambda: not showing(panel()), "escape")
    assert not children(main)
    command(8)
    wait(lambda: not win(), "shutdown", 35)
    time.sleep(1)
    start("--center")
    main, bar = shell()
    wait(lambda: has_width(56), "persist collapse")
    assert prefs()["pinned"] == [ids[1]]
    point(bar, 25, 24)
    wait(lambda: has_width(264), "persist expanded width")
    shot(bar, "rail-restored")
    point(bar, 60, 145)
    wait(lambda: visible(ids[1]), "persisted pinned target", 50)
    print("PASS restart preserves width, collapse and pinned identity", flush=True)
    point(bar, 45, box(bar)[1] * 96 / dpi(bar) - 70)
    wait(lambda: not any(showing(h) for h in children(main).values()), "fixed center")
    if "--navigation" in sys.argv:
        return
    search("开发者工具", "dev-toys", False)
    search("juyuwangkuaichuan", "lan-transfer")
    search("tpbjq", "image-editor")
    search("发送文件", "lan-transfer")
    search("外观与主题", "settings")
    time.sleep(0.6)
    shot(visible("settings"), "rail-action")
    wait(
        lambda: prefs()["recent"][:2] == ["settings", "lan-transfer"],
        "recent plugin order",
    )
    command(25)
    wait(lambda: showing(panel()), "recent list")
    edit = control(panel(), 101)
    message(edit, 0x100, 40, 1)
    message(edit, 0x100, 13, 1)
    wait(lambda: visible("lan-transfer"), "recent keyboard choice", 15)
    print(
        "PASS recent + keyboard. Action target checked, section requires visual review.",
        flush=True,
    )


if __name__ == "__main__":
    if len(sys.argv) not in [2, 4] or (
        len(sys.argv) == 4 and sys.argv[2] not in ("--navigation", "--full")
    ):
        raise SystemExit(__doc__)
    if len(sys.argv) == 4:
        Path(sys.argv[3]).mkdir(parents=True, exist_ok=True)
    demo(
        Path(sys.argv[1]).resolve(strict=True),
        [],
        scenario=scenario,
        launch_args=("--center",),
    )
