"""Offline packaged Time Album smoke test, isolated Win32 desktop at 96 DPI.

python -B tests/perf/album.py build/clean12/Doujiao2-Preview12/dj-core.exe --screens build/check-album
"""

import argparse
import ctypes as c
import datetime as dt
import json
import os
import sqlite3
import sys
import time
from contextlib import closing
from pathlib import Path

from run import B, H, demo, expect, fn, u, w, wait
from tabs import box, children, parent, ping, point, shot, showing

PROJECT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PROJECT / "build/pydeps"))
from PIL import Image  # noqa: E402


# Six photos per date. The centre colour identifies the photo independently
# of font rasterization, JPEG rounding and the current language of the host.
def colour(i):
    return (32 + (i % 6) * 38, 32 + (i // 6) * 14, 180 - (i % 4) * 32)


def seed(root, *, single=False):
    sandbox = root.parents[2]
    assert root.name.startswith("perf-")
    assert Path(os.environ["LOCALAPPDATA"]) == sandbox
    assert Path(os.environ["APPDATA"]) == sandbox / "Roaming"
    photos = sandbox / "album-samples"
    photos.mkdir()
    path = root / "time-album/album.db"
    path.parent.mkdir(exist_ok=True)
    assert not path.exists()
    # Use the actual plugin schema and seed EXIF-equivalent metadata locally.
    schema = (PROJECT / "crates/time-album/src/db.rs").read_text(encoding="utf-8")
    schema = (
        schema.split("conn.execute_batch(", 1)[1].split('r#"', 1)[1].split('"#', 1)[0]
    )
    places = [(31.23, 121.47, "上海"), (39.90, 116.40, "北京"), (22.54, 114.06, "深圳")]
    with closing(sqlite3.connect(path)) as db:
        db.executescript(schema)
        db.execute(
            "INSERT INTO sources(id,kind,name,location) VALUES('demo','local','合成样本',?)",
            (str(photos),),
        )
        db.executemany(
            "INSERT INTO album_kv VALUES(?, '0')",
            [
                (k,)
                for k in ("osm_tiles_enabled", "idle_face_scan", "ai_consent_enabled")
            ],
        )
        # Avoid the movable on-this-day banner above the tested controls.
        day = 10 if dt.datetime.now(dt.UTC).day != 10 else 11
        for i in range(1 if single else 72):
            month = 2025 * 12 + 5 - i // 6
            date = dt.datetime(month // 12, month % 12 + 1, day, tzinfo=dt.UTC)
            name = f"sample-{i:02d}.png"
            img = Image.new("RGB", (240, 160), colour(i))
            img.paste((244, 214, 128), (0, 0, 240, 15))
            img.paste((30, 68, 120), (0, 145, 240, 160))
            img.save(photos / name)
            lat, lng, place = places[i % 3]
            if i >= 18 and i % 3 == 1:
                place = f"测试地点 {i}"
                lat, lng = 20 + i * 0.3, 102 + i * 0.2
            db.execute(
                """INSERT INTO photos(source_id,rel_key,file_name,size_bytes,taken_at,
                   date_day,width,height,lat,lng,place_name)
                   VALUES('demo',?,?,?,?,?,240,160,?,?,?)""",
                (
                    name,
                    name,
                    (photos / name).stat().st_size,
                    int(date.timestamp()) + i,
                    str(date.date()),
                    lat + i * 0.001,
                    lng,
                    place,
                ),
            )
        db.commit()
    return path


def near(image, x, y, want, tolerance=8):
    return all(abs(a - b) <= tolerance for a, b in zip(image.getpixel((x, y)), want))


def scenario(start, job, root, profile, win, core, screens):
    path = seed(root, single=args.replace_photo)
    if args.replace_photo:
        with closing(sqlite3.connect(path)) as db:
            db.execute(
                """UPDATE photos SET ai_caption='old caption',ocr_text='old OCR',
                   smart_tags_json='["auto"]',custom_tags_json='["manual"]'"""
            )
            db.commit()
    main = win()
    assert u.GetDpiForWindow(main) == 96, "pixel checks require 100% scaling"
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1420, 870, 0x0014))
    index = json.loads((root / "native-v1/apps.json").read_bytes())
    rows = sorted(index.values(), key=lambda r: r["current"]["order"])
    i = next(i for i, r in enumerate(rows) if r["current"]["id"] == "time-album")
    expect(u.PostMessageW(main, 0x111, 1001 + i * 10, 0))

    def album():
        return next(
            (
                h
                for name, h in children(main).items()
                if "时光相册" in name and parent(h) == main and showing(h)
            ),
            None,
        )

    wait(album, "missing album pane", 45)
    view = album()
    assert box(view) == (1196, 779), box(view)

    def check(name, predicate, timeout=12):
        end = time.monotonic() + timeout
        while True:
            assert view == album()
            ping(view)
            time.sleep(0.24)
            shot(view, name)
            with Image.open(screens / (name + ".png")) as frame:
                if predicate(frame):
                    print(name, frame.size, "PASS", flush=True)
                    return
            if time.monotonic() >= end:
                raise AssertionError(f"unexpected album frame: {name}.png")

    def click(x, y):
        assert view == album()
        point(view, x, y)
        time.sleep(0.25)

    def first(frame):
        return all(near(frame, 93 + k * 168, 500, colour(5 - k)) for k in range(6))

    def displayed(frame, index):
        return all(
            near(frame, x, y, colour(index))
            for x in (270, 430, 580)
            for y in (325, 402, 480)
        )

    def wheel(x, y, n):
        pt = w.POINT(x, y)
        expect(fn(u, "ClientToScreen", B, H, c.POINTER(w.POINT))(view, c.byref(pt)))
        expect(u.PostMessageW(view, 0x200, 0, (y << 16) | x))
        for i in range(abs(n)):
            delta = (120 if n > 0 else -120) & 65535
            expect(
                u.PostMessageW(view, 0x20A, delta << 16, (pt.y << 16) | (pt.x & 65535))
            )
            time.sleep(0.12)
        time.sleep(0.25)

    if args.replace_photo:
        # The same in-memory tile must refresh. Closing and reopening the tab
        # would mask stale GPUI caches even if the database were correct.
        def swatch(frame, rgb):
            return any(near(frame, 90, y, rgb) for y in range(384, 650, 8))

        check("replace-before", lambda im: swatch(im, colour(0)), 25)
        location = root.parents[2] / "album-samples/sample-00.png"
        color = (32, 158, 116)
        Image.new("RGB", (360, 240), color).save(location)
        with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
            taken = db.execute("SELECT taken_at FROM photos").fetchone()[0]
            os.utime(location, (taken, taken))
            click(1145, 26)
            expect(u.PostMessageW(view, 0x200, 0, (320 << 16) | 920))
            wait(
                lambda: db.execute("SELECT width FROM photos").fetchone() == (360,),
                "rescan replacement",
            )
            row = db.execute(
                """SELECT lat,lng,place_name,ocr_text,ai_caption,smart_tags_json,custom_tags_json FROM photos"""
            ).fetchone()
        print("replacement fields", row, flush=True)
        check(
            "replace-after",
            lambda im: swatch(im, color) and not swatch(im, colour(0)),
            8,
        )
        assert row[:5] == (None, None, "", "", "")
        # A fresh thumbnail may already have generated new automatic labels.
        assert "auto" not in json.loads(row[5])
        assert json.loads(row[6]) == ["manual"]
        return

    # The stable packages retain continuous loading and the Preview 14 slideshow toolbar.
    version = (core.parent / "version.txt").read_text().strip()
    continuous = version == "2.0.0-preview.14" or "-" not in version
    check("initial", first, 25)
    wheel(320, 505, -5)
    check(
        "floating",
        lambda im: (
            near(im, 1105, 90, (222, 236, 230)) and near(im, 93, 416, colour(11))
        ),
    )
    click(1144, 344)
    check("back-to-top", first)
    if continuous:
        # Scrolling alone must get beyond the first 60. Check the actual last
        # image before using the month rail, then restore the same scroll anchor.
        def last_day(im):
            return any(
                near(im, 93, y, colour(71)) and near(im, 261, y, colour(70))
                for y in range(85, im.height - 46, 10)
            )

        wheel(320, 505, -47)
        time.sleep(0.6)
        wheel(320, 505, -32)
        wheel(320, 505, -12)
        check("continued", last_day)
        with Image.open(screens / "continued.png") as previous:
            # Detect a shifted day or a changing placeholder height. Ignore
            # text, the scrollbar fade, and any focused controls.
            before_anchor = [
                y
                for y in range(80, previous.height - 48)
                if near(previous, 93, y, colour(71))
            ]
        expect(u.PostMessageW(main, 0x111, 11, 0))
        wait(lambda: not showing(view), "hide album")
        expect(u.PostMessageW(main, 0x111, 1006 + i * 10, 0))
        time.sleep(1.25)
        expect(u.PostMessageW(main, 0x111, 1001 + i * 10, 0))
        wait(album, "resume album")
        check("resume-continued", last_day)
        with Image.open(screens / "resume-continued.png") as resumed:
            after_anchor = [
                y
                for y in range(80, resumed.height - 48)
                if near(resumed, 93, y, colour(71))
            ]
            assert (
                before_anchor
                and after_anchor
                and abs(before_anchor[0] - after_anchor[0]) <= 2
            ), (before_anchor[:1], after_anchor[:1])
        wheel(320, 505, 90)
        check("continued-return", first)
        click(1144, 96)
        time.sleep(0.5)
        click(1144, 157)  # 2024, second year in the picker
        time.sleep(0.5)
    else:
        click(283, 319)
        check("next", lambda im: near(im, 93, 500, colour(65)))
    click(1144, 288)
    check("oldest", lambda im: near(im, 93, 500, colour(71)))
    click(1144, 96)
    # The year and the month occupy the same slot on successive frames.
    # Allow each layout to finish before dispatching a new, distinct click.
    time.sleep(0.55)
    click(1144, 130)
    time.sleep(0.55)
    click(1144, 130)
    check("year-jump", first)
    click(562, 28)
    check(
        "map",
        lambda im: (
            near(im, 60, 268, (222, 236, 230)) and near(im, 1150, 272, (20, 120, 85))
        ),
    )
    wheel(1060, 412, -5)
    check(
        "place-scroll",
        lambda im: (
            near(im, 60, 268, (222, 236, 230))
            and near(im, 1150, 461, (20, 120, 85))
            and not near(im, 1150, 272, (20, 120, 85))
        ),
    )
    with (
        Image.open(screens / "map.png") as a,
        Image.open(screens / "place-scroll.png") as b,
    ):
        assert (
            a.crop((31, 195, 861, 604)).tobytes()
            == b.crop((31, 195, 861, 604)).tobytes()
        )
    click(637, 28)
    check(
        "trips",
        lambda im: (
            near(im, 618, 18, (222, 236, 230)) and near(im, 60, 268, (248, 250, 249))
        ),
    )
    click(560, 28)
    wheel(1060, 412, 10)
    click(990, 254)
    pin = (179, 57, 47)
    check("shanghai", lambda im: near(im, 451, 404, pin))
    click(904, 249)
    # An unchanged city pin cannot pass. At street zoom, individual
    # photo points straddle the centred target on its meridian.
    check("locate", lambda im: all(near(im, 451, y, pin) for y in (364, 404, 445)))
    click(365, 653)
    check(
        "filtered",
        lambda im: (
            near(im, 93, 500, colour(3))
            and near(im, 261, 500, colour(0))
            and near(im, 429, 500, (248, 250, 249))
        ),
    )
    click(260, 28)
    check("restored", first)
    click(93, 500)
    check("viewer", lambda im: displayed(im, 5))

    def key(code, scan):
        assert view == album()
        time.sleep(0.65)
        down = (scan << 16) | 1
        for message, event in ((0x100, down), (0x101, 0xC0000000 | down)):
            expect(u.PostMessageW(view, message, code, event))
            time.sleep(0.1)

    key(0x27, 0x14D)  # Right
    check("viewer-next", lambda im: displayed(im, 4))
    key(0x25, 0x14B)  # Left
    check("viewer-prev", lambda im: displayed(im, 5))
    key(0x1B, 1)
    check("closed", first)
    click(
        312 if continuous else 378,
        319,
    )
    check("slide1", lambda im: displayed(im, 5))
    # No input between frames. A still preview or changing chrome cannot pass.
    check("slide2", lambda im: displayed(im, 4))
    key(0x1B, 1)
    check("after-slideshow", first)
    expect(resize(main, 0, 0, 0, 1050, 820, 0x0014))
    check("compact", lambda im: im.size == (826, 729) and near(im, 93, 530, colour(5)))
    click(570, 25)
    check("compact-map", lambda im: near(im, 295, 420, pin))
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        assert db.execute(
            "SELECT value FROM album_kv WHERE key='osm_tiles_enabled'"
        ).fetchone() == ("0",)
        assert db.execute("SELECT count(*) FROM map_tiles").fetchone() == (0,)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    parser.add_argument("--replace-photo", action="store_true")
    args = parser.parse_args()
    args.screens.mkdir(parents=True, exist_ok=True)
    # tabs.shot uses the positional output directory of the shared harness.
    sys.argv[:] = [
        sys.argv[0],
        str(args.core),
        "--screens",
        str(args.screens.resolve()),
    ]
    demo(args.core.resolve(), [], args.screens.resolve(), scenario, ())
