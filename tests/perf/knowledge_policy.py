"""Exercise the packaged knowledge policy controls on run.demo's private desktop.

py -3 -B tests/perf/knowledge_policy.py path/to/dj-core.exe --screens build/policy
"""

import argparse
import ctypes as c
import json
import os
import sqlite3
import time
from contextlib import closing
from pathlib import Path

from knowledge14 import wheel
from run import B, H, demo, expect, fn, u, w, wait
from tabs import box, capture, children, control, parent, pid, ping, point, showing
from theme12 import choose_file


def ink(image, region):
    return sum(value < 155 for value in image.crop(region).convert("L").tobytes())


def redock(main, view):
    def click(frame, action):
        button = control(frame, action)
        assert button and showing(button) and u.IsWindowEnabled(button)
        ping(button)
        width, height = box(button)
        point(button, width / 2, height / 2)

    process = pid(view)
    click(main, 12)
    wait(
        lambda: parent(view) not in (None, 0, main) and showing(view),
        "detach knowledge settings",
    )
    frame = parent(view)
    time.sleep(0.6)
    assert pid(view) == process and showing(frame)
    click(frame, 13)
    wait(
        lambda: parent(view) == main and showing(view) and not u.IsWindow(frame),
        "return knowledge settings",
    )
    assert pid(view) == process


def verify_reset(defaults, draft, saved, inherited, row):
    # Compare each control to the same window before changing its policy.
    # A successful SQL deletion alone cannot catch an old draft reappearing.
    rule = (185, row - 124, 325, row - 101)
    template = (883, row - 67, 955, row - 44)
    options = (855, row - 6, 1016, row + 108)
    for label, area, changed in [
        ("current rule", rule, saved),
        ("template selection", template, draft),
        ("AI and semantic reminder controls", options, draft),
    ]:
        original = defaults.crop(area).tobytes()
        assert changed.crop(area).tobytes() != original, f"{label} did not change"
        assert inherited.crop(area).tobytes() == original, f"{label} did not reset"
    assert inherited.getpixel((190, row)) == (20, 120, 85), "save row did not collapse"


def scenario(start, job, root, profile, win, core, screens, *, frames):
    scratch = Path(os.environ["LOCALAPPDATA"]).resolve()
    assert profile.startswith("perf-") and scratch.name.startswith("djbench-")
    assert root.resolve() == scratch / "Doujiao2" / "profiles" / profile
    sample = scratch / "policy-fixture.md"
    sample.write_text(
        "# 住宿标准\n合成住宿标准每晚 350 元。\n\n# 报销期限\n返程后七天。",
        encoding="utf-8",
    )
    main = win()
    assert u.GetDpiForWindow(main) == 96
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1420, 870, 0x14))
    slots = json.loads((root / "native-v1/apps.json").read_bytes())
    apps = sorted((v["current"] for v in slots.values()), key=lambda app: app["order"])
    index = next(i for i, app in enumerate(apps) if app["id"] == "knowledge-base")
    name = apps[index]["title"]
    expect(u.PostMessageW(main, 0x111, 1001 + index * 10, 0))

    def active():
        return next(
            (
                h
                for title, h in children(main).items()
                if name in title and parent(h) == main and showing(h)
            ),
            None,
        )

    wait(active, "knowledge view", 35)
    h = active()
    wait(lambda: any(root.rglob("knowledge.sqlite3")), "empty knowledge database")
    (path,) = root.rglob("knowledge.sqlite3")
    assert path.resolve().is_relative_to(root.resolve())

    def snapshot(label, pause=0.65):
        time.sleep(pause)
        assert h == active()
        ping(h)
        image = capture(h).convert("RGB")
        assert image.size == (1196, 779) and image.getcolors(50) is None, image.size
        image.save(screens / (label + ".png"))
        print(label, flush=True)
        return image

    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:

        def policy():
            if not db.execute(
                "SELECT 1 FROM sqlite_master WHERE name='kb_policy'"
            ).fetchone():
                return []
            return db.execute(
                "SELECT owner,owner_key,recipe,ask_ai,remind_vector FROM kb_policy"
            ).fetchall()

        def empty():
            for table in (
                "entries",
                "revisions",
                "events",
                "chunks",
                "vectors",
                "kb_segments",
            ):
                assert db.execute(f"SELECT count(*) FROM {table}").fetchone() == (0,), (
                    table
                )

        time.sleep(1.5)
        empty()
        assert not policy()
        for _ in range(5):
            point(h, 1120, 22)
            settings = snapshot("settings", 1.2)
            if settings.getpixel((978, 290)) == (20, 120, 85):
                break
        else:
            raise AssertionError("settings did not finish loading")
        wheel(h, -10)
        before = snapshot("before-coverage")
        point(h, 965, 450)
        checked = snapshot("coverage", 1.2)
        area = (185, 473, 300, 488)
        assert ink(before, area) == 0 and ink(checked, area) > 100, (
            "missing coverage result"
        )
        for _ in range(5):
            wheel(h, 1)
            image = snapshot("defaults")
            rows = [
                y for y in range(60, 715) if image.getpixel((190, y)) == (20, 120, 85)
            ]
            assert rows, "policy controls out of view"
            y = (rows[0] + rows[-1]) // 2
            print("policy row", y, flush=True)
            if 250 <= y <= 464:
                break
        else:
            raise AssertionError("policy controls not centered")
        point(h, 986, y - 57)
        snapshot("templates")
        point(h, 927, y + 28)
        draft = snapshot("draft")
        default_row = y
        y += 140
        assert draft.getpixel((190, y)) == (20, 120, 85), "document controls missing"
        redock(main, h)
        returned = snapshot("returned")
        template = (883, default_row - 67, 955, default_row - 44)
        assert returned.crop(template).tobytes() == draft.crop(template).tobytes()
        assert not policy(), "redocking saved a pending policy"
        print("Unsaved document policy survived detach and return PASS", flush=True)
        point(h, 405, y)
        choose_file(h, sample)
        scanned = snapshot("scanned", 1.2)
        point(h, 405, y)
        trial = snapshot("trial", 2)
        # The filename/status line and the first section heading are both
        # absent after a scan alone. Require a rendered excerpt before saving.
        title = (185, y + 28, 500, y + 49)
        section = (185, y + 109, 280, y + 126)
        assert ink(scanned, title) < 40 and ink(trial, title) > 400, (
            "missing trial status"
        )
        assert ink(trial, section) > 130, "missing first trial section"
        empty()
        assert not policy()
        point(h, 225, y)
        wait(
            lambda: policy() == [("space", "工作", "document", 0, 1)],
            "document policy saved",
            10,
        )
        saved = snapshot("saved")
        point(h, 320, y)
        wait(lambda: not policy(), "inherit default policy", 10)
        inherited = snapshot("inherited")
        empty()
        # Let run.demo exit the process normally before reporting any stale
        # controls. A forced shutdown can leave the temporary view.dll mapped.
        frames.extend((image, draft, saved, inherited, default_row))


if __name__ == "__main__":
    from functools import partial

    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    args = parser.parse_args()
    args.screens.mkdir(exist_ok=True, parents=True)
    frames = []
    try:
        demo(
            args.core.resolve(strict=True),
            [],
            args.screens,
            partial(scenario, frames=frames),
            ("--center",),
        )
    finally:
        # Keep the UI verdict visible even when a temporary DLL is still locked.
        if frames:
            verify_reset(*frames)
    print("Document policy trial, save, reset and coverage PASS")
