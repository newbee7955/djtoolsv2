"""Exercise the shared themes on a private desktop with a synthetic profile.

python tests/perf/theme12.py <path-to-dj-core.exe> - <screenshots>
Requires Pillow and a 96 DPI Windows desktop. No system setting is modified.
"""

import ctypes as c
import json
import sys
import time
from pathlib import Path

from paired import capture, until_pixel
from PIL import Image
from run import DWORD, B, H, P, demo, expect, find, fn, k, u, w, wait, waitproc
from tabs import (
    box,
    children,
    parent,
    pid,
    ping,
    point,
    send,
    shot,
    showing,
    title,
    type_in,
)

LIGHT = 0xF3F7F5
BLACK = 0x15181B
CUSTOM = 0x262337


def bgr(rgb):
    return (rgb >> 16) | (rgb & 0xFF00) | ((rgb & 255) << 16)


def screenshot(view, name):
    shot(view, name)
    with Image.open(Path(sys.argv[3]) / (name + ".png")) as img:
        return img.convert("RGB")


def choose_file(view, path, save=False):
    caption = "保存到新文件" if save else "选择本次处理的文件"

    def dialog():
        h = find("#32770", caption)
        return h if h and pid(h) == pid(view) and showing(h) else None

    wait(dialog, "no file picker " + caption, 8)
    dlg = dialog()
    # GetOpenFileNameW/GetSaveFileNameW expose the filename edit inside
    # cmb13 (0x47c). Send text only to this process's own dialog.
    edit = []

    def collect(h, _):
        name = c.create_unicode_buffer(64)
        u.GetClassNameW(h, name, len(name))
        if name.value == "Edit" and showing(h) and pid(h) == pid(view):
            edit.append(h)
        return True

    time.sleep(0.4)
    u.EnumChildWindows(dlg, c.WINFUNCTYPE(B, H, w.LPARAM)(collect), 0)
    assert edit, "missing file name edit"
    edit.sort(key=lambda h: u.GetDlgCtrlID(h) not in (0x480, 0x3E9))
    data = c.create_unicode_buffer(str(path))
    assert send(edit[0], 0x000C, 0, c.addressof(data))
    expect(u.PostMessageW(dlg, 0x111, 1, 0))
    wait(lambda: not u.IsWindow(dlg), "file picker did not close", 8)
    ping(view)
    time.sleep(0.45)


def exercise(start, job, root, profile, win, core, samples):
    main = win()
    assert u.GetDpiForWindow(main) == 96
    assert profile.startswith("perf-") and root.name == profile
    if len(sys.argv) > 4 and sys.argv[4] == "--upgrade":
        updated = Path(sys.argv[5]).resolve(strict=True)
        assert waitproc(start("--upgrade", str(updated)).hp, 60000) == 0
        expect(u.PostMessageW(main, 0x111, 7, 0))
        time.sleep(0.8)
    installed = json.loads((root / "native-v1/apps.json").read_bytes())
    state = root / "theme.json"
    preview = root / "theme.preview"

    def open_view(name, api, *args):
        app = installed[name]["current"]
        assert app["api"] == api
        print("Opening", name, args, flush=True)
        launcher = start("--open", name, *args)
        assert waitproc(launcher.hp, 45000) == 0
        status = DWORD()
        expect(fn(k, "GetExitCodeProcess", B, H, P)(launcher.hp, c.byref(status)))

        def active():
            return next(
                (
                    h
                    for text, h in children(main).items()
                    if app["title"] in text and showing(h)
                ),
                None,
            )

        try:
            assert status.value == 0, (name, args, status.value)
            wait(active, name + " did not open", 45)
        except Exception:
            print("Main", title(main), children(main), flush=True)
            shot(main, "failed-open-" + name)
            raise
        h = active()
        ping(h)
        time.sleep(0.9)
        return h

    def match(h, rgb, label, host=False):
        x, y = (box(h)[0] - 75, 3) if host else (5, 6)
        try:
            with capture(h) as pixel:
                until_pixel(pixel, x, y, bgr(rgb))
        except Exception:
            shot(h, "error-" + label)
            raise

    expect(u.SetWindowPos(main, 0, 0, 0, 1420, 920, 0x14))
    settings = open_view("settings", 3)
    shot(settings, "general")
    tools = open_view("dev-toys", 2)
    match(tools, LIGHT, "api2")
    expect(u.PostMessageW(main, 0x111, 12, 0))
    wait(
        lambda: parent(tools) and parent(tools) != main and showing(tools), "pop tools"
    )
    frame = parent(tools)
    assert frame != main and showing(frame)
    view = open_view("settings", 3)
    assert view == settings
    point(view, 100, 151)  # Appearance in the nested preferences group
    time.sleep(0.5)
    ids = (pid(main), pid(tools), pid(view))

    def verify(rgb, stage):
        assert parent(view) == main and parent(tools) == frame
        assert showing(frame) and showing(view) and showing(tools)
        for h, label in [
            (main, "host"),
            (frame, "frame"),
            (view, "api3"),
            (tools, "api2-floating"),
        ]:
            match(h, rgb, stage + "-" + label, h in (main, frame))
            ping(h)
        assert (pid(main), pid(tools), pid(view)) == ids
        shot(main, stage + "-main")
        shot(frame, stage + "-frame")
        print(stage, hex(rgb), "host, API 3 and floating API 2 PASS", flush=True)

    verify(LIGHT, "initial")
    initial = screenshot(view, "initial-settings")
    assert initial.size == (1196, 829)
    assert initial.getpixel((942, 250)) == (24, 119, 166), "missing accent palette"
    bar, base = 79, 182

    def button(x, y=bar):
        point(view, x, y)
        expect(u.PostMessageW(view, 0x200, 0, (32 << 16) | 8))
        time.sleep(0.25)

    button(999, base)  # Black
    wait(preview.exists, "preview was not created", 5)
    assert not state.exists()
    verify(BLACK, "preview")
    button(444)  # Cancel
    wait(lambda: not preview.exists(), "preview was not cancelled")
    verify(LIGHT, "cancelled")

    button(942, 250)
    wait(preview.exists, "swatch preview missing")
    button(1060, 457)
    shot(view, "accent-radius")
    swatch = root / "swatch.json"
    button(755)
    choose_file(view, swatch, save=True)
    draft = json.loads(swatch.read_bytes())
    assert draft["colors"]["accent"] == "#1877A6" and draft["radius"] == 10
    assert not state.exists()
    button(444)
    wait(lambda: not preview.exists(), "swatch and radius were not reverted")

    # Exercise the editor controls directly, independent of imported presets.
    def saved_active():
        return json.loads(state.read_bytes())["active"]

    button(400, 517)  # Advanced
    shot(view, "advanced")
    point(view, 502, 649)
    time.sleep(0.45)
    type_in(view, "DDEAE5")
    time.sleep(0.5)
    shot(view, "advanced-input")
    wait(preview.exists, "advanced field did not start preview", 4)
    verify(0xDDEAE5, "advanced-preview")
    button(400, 517)
    point(view, 480, 742)
    time.sleep(0.45)
    type_in(view, "Sample")
    button(1018, 742)
    shot(view, "named")
    wait(lambda: state.exists() and not preview.exists(), "named theme not saved", 4)
    assert saved_active()["colors"]["sidebar"] == "#DDEAE5"
    assert json.loads(state.read_bytes())["saved"] == [["Sample", saved_active()]]
    button(950, 314)  # Compact
    time.sleep(0.45)
    shot(view, "compact")
    button(359)
    wait(lambda: saved_active()["density"] == "compact", "density did not persist", 4)
    button(516)  # Restore default, followed by save
    time.sleep(0.45)
    button(359)
    wait(lambda: saved_active()["density"] == "normal", "density reset failed", 4)
    button(1060, 384)
    time.sleep(0.45)
    button(1060, 387)
    time.sleep(0.45)
    shot(view, "font")
    button(359)
    wait(lambda: saved_active()["font_size"] == 16, "font did not persist", 4)
    button(541)
    time.sleep(0.45)
    button(359)
    wait(lambda: saved_active()["font_size"] == 14, "font reset failed", 4)
    button(1053, base)
    verify(0x0B1629, "blue")
    button(892, base)
    button(359)
    wait(lambda: saved_active()["base"] == "system", "system selection failed", 4)
    with capture(view) as pixel:
        current = pixel(5, 6)
    assert current in (bgr(LIGHT), bgr(BLACK))
    verify(bgr(current), "system")
    print(
        "Advanced input, named theme, density, font, blue and system PASS", flush=True
    )

    button(999, base)
    wait(preview.exists, "second preview missing", 5)
    button(359)  # Save
    wait(lambda: state.exists() and not preview.exists(), "theme save failed")
    saved = state.read_bytes()
    assert json.loads(saved)["active"]["base"] == "dark"
    verify(BLACK, "saved")

    bad = root / "invalid-theme.json"
    spec = json.loads(saved)["active"]
    spec["colors"]["text"] = "#15181B"
    bad.write_text(json.dumps(spec), encoding="utf8")
    button(628)  # Import
    choose_file(view, bad)
    assert not preview.exists() and state.read_bytes() == saved
    error = screenshot(view, "import-rejected").crop((200, 30, box(view)[0], 185))
    assert (
        sum(
            count
            for count, (r, g, b) in error.getcolors(error.width * error.height)
            if r > 200 and r > g + 35 and r > b + 35
        )
        > 20
    ), "missing contrast error"
    verify(BLACK, "invalid-import")
    valid = root / "custom-theme.json"
    spec["colors"]["text"] = None
    spec["colors"]["sidebar"] = "#262337"
    spec["colors"]["accent"] = "#C7BCFF"
    spec["radius"] = 12
    valid.write_text(json.dumps(spec), encoding="utf8")
    button(628)
    choose_file(view, valid)
    wait(preview.exists, "import failed")
    assert state.read_bytes() == saved
    verify(CUSTOM, "import-preview")
    exported = root / "exported-theme.json"
    button(755)
    choose_file(view, exported, save=True)
    wait(exported.exists, "no export")
    assert json.loads(exported.read_bytes()) == spec
    button(359)
    wait(
        lambda: (
            json.loads(state.read_bytes())["active"] == spec and not preview.exists()
        ),
        "custom theme did not persist",
    )
    verify(CUSTOM, "import-saved")

    late = open_view("file-workspace", 2)
    match(late, CUSTOM, "late-api2")
    assert open_view("settings", 3) == view
    verify(CUSTOM, "reactivated")
    button(516)  # Restore defaults (preview only)
    wait(preview.exists, "restore preview failed")
    verify(LIGHT, "restore-default")
    expect(u.PostMessageW(view, 0x10, 0, 0))
    wait(
        lambda: not u.IsWindow(view) and not preview.exists(),
        "closing settings left a preview",
    )
    match(main, CUSTOM, "closed-host", True)
    match(tools, CUSTOM, "closed-floating")
    assert json.loads(state.read_bytes())["active"] == spec
    print(
        "JSON preview/export, late window, restore and close rollback PASS", flush=True
    )


if __name__ == "__main__":
    Path(sys.argv[3]).mkdir(parents=True, exist_ok=True)
    demo(Path(sys.argv[1]).resolve(strict=True), [], None, exercise, ("--center",))
