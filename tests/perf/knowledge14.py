"""Scroll the real knowledge view on run.py's private desktop at 96 DPI.

python -B tests/perf/knowledge14.py path/to/dj-core.exe --screens build/kb14
"""

import argparse
import ctypes as c
import hashlib
import json
import os
import sqlite3
import sys
import time
from contextlib import closing
from pathlib import Path

from PIL import Image
from run import B, H, demo, expect, fn, u, w, wait
from tabs import children, parent, ping, point, shot, showing, type_in


def seed(root, profile):
    assert profile.startswith("perf-")
    scratch = Path(os.environ["LOCALAPPDATA"]).resolve()
    assert scratch.name.startswith("djbench-")
    assert root.resolve() == scratch / "Doujiao2" / "profiles" / profile
    wait(lambda: any(root.rglob("knowledge.sqlite3")), "empty profile database")
    (path,) = root.rglob("knowledge.sqlite3")
    assert path.resolve().is_relative_to(root.resolve())
    with closing(sqlite3.connect(path.as_uri() + "?mode=rw", uri=True)) as db:
        assert db.execute("SELECT count(*) FROM entries").fetchone() == (0,)
        with db:
            for i in range(1, 98):
                # Newest first. Only the last item appears in the pending filter.
                title = ("█" * 25 + "  " if i == 1 else "") + f"滚动验收 {98 - i:03d}"
                text = f"本机合成样例 {i}"
                stamp = 1700000000 + i
                db.execute(
                    "INSERT INTO entries(id,source,reference,private,updated_at) "
                    "VALUES(?, '手动收录', '', 0, ?)",
                    (i, stamp),
                )
                db.execute(
                    "INSERT INTO revisions(id,version,title,body,category,tags,digest,sensitive,created_at) "
                    "VALUES(?,1,?,?,'样例',?,?,0,?)",
                    (
                        i,
                        title,
                        text,
                        "ai:pending" if i == 1 else "验收",
                        hashlib.sha256(text.encode()).digest(),
                        stamp,
                    ),
                )
                db.execute(
                    "INSERT INTO events(id,version,label,created_at) VALUES(?,1,'收录待审',?)",
                    (i, stamp),
                )


def wheel(h, ticks):
    x, y = 566, 510
    pt = w.POINT(x, y)
    expect(fn(u, "ClientToScreen", B, H, c.POINTER(w.POINT))(h, c.byref(pt)))
    expect(u.PostMessageW(h, 0x200, 0, (y << 16) | x))
    for _ in range(abs(ticks)):
        delta = (600 if ticks > 0 else -600) & 65535
        expect(u.PostMessageW(h, 0x20A, delta << 16, (pt.y << 16) | (pt.x & 65535)))
        time.sleep(0.055)


def marker(im):
    # Measure dark ink along the title line. Calibrate against the same item
    # in the one-result view so this test fails if the font lacks the glyph.
    band = im.convert("L").crop((310, 180, 570, im.height - 75))
    pixels = band.tobytes()
    return max(
        sum(x < 140 for x in pixels[i : i + 260]) for i in range(0, len(pixels), 260)
    )


def count_strip(im):
    return im.crop((380, 62, 540, 98)).tobytes()


def published_fixture(root, profile):
    # The private desktop already populated and checked this synthetic profile.
    scratch = Path(os.environ["LOCALAPPDATA"]).resolve()
    assert profile.startswith("perf-") and scratch.name.startswith("djbench-")
    assert root.resolve() == scratch / "Doujiao2" / "profiles" / profile
    (path,) = root.rglob("knowledge.sqlite3")
    assert path.resolve().is_relative_to(root.resolve())
    marker = "😀 重复条款请核对。"
    tail = marker + " juniper42 报销应在七天内提交。"
    text = marker + "本机合成的前置段落。" * 260 + "\n" + tail
    with closing(sqlite3.connect(path.as_uri() + "?mode=rw", uri=True)) as db:
        assert db.execute("SELECT count(*) FROM entries").fetchone() == (97,)
        with db:
            db.execute(
                "INSERT INTO entries(id,head,published,source,reference,private) "
                "VALUES(98,2,1,'手动收录','',0)"
            )
            for v, title, body in [
                (1, "已发布的报销制度", text),
                (2, "不可引用的待审稿", "未审稿变更为三天"),
            ]:
                db.execute(
                    "INSERT INTO revisions(id,version,title,body,category,tags,digest,sensitive) "
                    "VALUES(98,?,?,?,'样例','验收',?,0)",
                    (v, title, body, hashlib.sha256(body.encode()).digest()),
                )
            # A legacy FTS row has no kb_chunks entry. The excerpt is unique.
            db.execute(
                "INSERT INTO chunks(title,labels,terms,passage,entry,version) "
                "VALUES('样例','','juniper42',?,98,1)",
                (tail,),
            )
    return path


def scenario(start, job, root, profile, win, core, screens):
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

    try:
        wait(active, "knowledge view", 16)
    except RuntimeError:
        print(children(main), flush=True)
        shot(main, "missing-knowledge")
        raise
    h = active()
    time.sleep(1.5)
    seed(root, profile)

    def snapshot(label, pause=0.55):
        time.sleep(pause)
        assert h == active()
        ping(h)
        shot(h, label)
        with Image.open(screens / (label + ".png")) as image:
            assert image.getcolors(50) is None
            return image.copy()

    if options.evidence:
        path = published_fixture(root, profile)
        point(h, 40, 22)
        snapshot("search-start", 0.85)
        point(h, 270, 121)
        type_in(h, "juniper42")
        results = snapshot("search-query", 1.2)
        if options.calibrate:
            return
        point(h, 948, 243)
        detail = snapshot("evidence-expanded")
        detail_area = (774, 265, 1116, 350)
        assert results.crop(detail_area).tobytes() != detail.crop(detail_area).tobytes()
        point(h, 990, 302)
        original = snapshot("evidence-original")
        # The selected background must occur inside the text, below the header.
        # The final paragraph is beyond the first screen and the draft lacks it.
        body = original.crop((25, 81, 900, 720)).convert("RGB")
        highlighted = sum(
            n
            for n, (r, g, b) in body.getcolors(body.width * body.height)
            if 210 <= r < 234 and g >= r + 10 and g > b > r
        )
        assert highlighted > 2000, ("missing visible excerpt", highlighted)
        point(h, 1143, 40)
        returned = snapshot("evidence-return")
        assert (
            returned.crop(detail_area).tobytes() == detail.crop(detail_area).tobytes()
        )
        expect(resize(main, 0, 0, 0, 920, 650, 0x14))
        snapshot("evidence-narrow")
        expect(resize(main, 0, 0, 0, 1420, 870, 0x14))
        time.sleep(0.5)
        with closing(sqlite3.connect(path.as_uri() + "?mode=rw", uri=True)) as db:
            assert db.execute(
                "SELECT head,published FROM entries WHERE id=98"
            ).fetchone() == (2, 1)
            with db:
                db.execute("UPDATE entries SET paused=1 WHERE id=98 AND published=1")
        point(h, 990, 302)
        stale = snapshot("evidence-invalid")
        assert (
            stale.crop((17, 213, 600, 310)).tobytes()
            == detail.crop((17, 213, 600, 310)).tobytes()
        )
        footer = stale.crop((14, stale.height - 37, 360, stale.height)).convert("RGB")
        assert (
            sum(
                n
                for n, (r, g, b) in footer.getcolors(footer.width * footer.height)
                if r > 155 and r > g + 70 and r > b + 70
            )
            > 35
        )

        # The old UI showed the red warning but still rendered a checked
        # summary selector. Calibrate the checkmark against the same result.
        def checked_pixels(image):
            box = image.crop((860, 225, 1050, 257)).convert("RGB")
            return sum(
                n
                for n, (r, g, b) in box.getcolors(box.width * box.height)
                if r < 55 and g > r + 60 and g > b + 12
            )

        assert checked_pixels(detail) > 150, "missing initial summary selection"
        assert checked_pixels(stale) < 40, "stale version still selected for summary"
        assert stale.crop(detail_area).tobytes() != detail.crop(detail_area).tobytes()
        with closing(sqlite3.connect(path.as_uri() + "?mode=rw", uri=True)) as db:
            with db:
                db.execute("UPDATE entries SET paused=0 WHERE id=98 AND published=1")
        point(h, 1150, 122)
        refreshed = snapshot("evidence-refreshed", 1.2)
        assert checked_pixels(refreshed) > 150, "fresh search did not restore selection"
        print(
            "Published v1, highlighted end of document, draft v2, return and revocation PASS"
        )
        return
    point(h, 222, 22)
    initial = snapshot("records-first")
    point(h, 80, 102)
    filtered = snapshot("records-filter")
    first, target = marker(initial), marker(filtered)
    print("first/filter ink", first, target, flush=True)
    assert target > first + 65, "pending filter did not isolate the 97th title"
    point(h, 80, 70)
    reset = snapshot("records-reset")
    threshold = (first + target) / 2
    assert marker(reset) < threshold
    if options.calibrate:
        print("Calibration only. No continuation checks.", flush=True)
        return

    assert count_strip(initial) == count_strip(reset) != count_strip(filtered)
    counts = {count_strip(reset)}
    for i in range(32):
        wheel(h, -12)
        current = snapshot("records-progress", 0.28)
        strip = count_strip(current)
        if strip not in counts:
            counts.add(strip)
            current.save(screens / f"records-batch-{len(counts)}.png")
        if marker(current) > threshold:
            break
    else:
        raise AssertionError("third batch never came into view")
    assert len(counts) >= 3, "expected distinct counters for 40, 80 and 97"
    wheel(h, -12)
    end = snapshot("records-end")
    assert marker(end) > threshold
    wheel(h, -8)
    again = snapshot("records-end-repeat")
    assert count_strip(end) == count_strip(again) and marker(again) > threshold
    point(h, 80, 102)
    after = snapshot("records-filter-after-append")
    assert marker(after) > threshold and count_strip(filtered) == count_strip(after)
    point(h, 138, 22)
    away = snapshot("records-away")
    assert marker(away) < threshold
    point(h, 222, 22)
    back = snapshot("records-return")
    assert marker(back) < threshold and count_strip(back) == count_strip(initial)
    expect(resize(main, 0, 0, 0, 920, 650, 0x14))
    snapshot("records-narrow")
    print("97 records, automatic continuation, endpoint, filter and tab reset PASS")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    parser.add_argument("--calibrate", action="store_true")
    parser.add_argument("--evidence", action="store_true")
    options = parser.parse_args()
    screens = options.screens.resolve()
    screens.mkdir(exist_ok=True, parents=True)
    sys.argv[:] = [sys.argv[0], str(options.core), "--screens", str(screens)]
    demo(options.core.resolve(strict=True), [], screens, scenario, ("--center",))
