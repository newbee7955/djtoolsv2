"""Private desktop, throwaway profile, no actual service credentials or capture.
python -B tests/perf/plugins13.py path/to/dj-core.exe --screens build/screens13
"""

import argparse
import ctypes as c
import datetime as dt
import json
import sqlite3
import statistics
import struct
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from pathlib import Path

from album import colour, seed
from compare12 import until
from PIL import Image
from run import B, H, P, demo, expect, find, fn, k, memory, u, w, wait, waitproc
from tabs import children, parent, pid, ping, point, shot, showing

PLUGINS = (
    "remote-assist",
    "video-analyzer",
    "object-storage",
    "screen-recorder",
    "samba-manager",
    "time-album",
    "settings",
)


def cpu_ms(job):
    # JOBOBJECT_BASIC_ACCOUNTING_INFORMATION starts with user and kernel time.
    buf = (c.c_int64 * 6)()
    expect(
        fn(k, "QueryInformationJobObject", B, H, w.DWORD, P, w.DWORD, P)(
            job, 1, buf, c.sizeof(buf), None
        )
    )
    return (buf[0] + buf[1]) / 10000


def metadata_writer(path, started, finished):
    # Only write image metadata, never the inputs used to group people.
    with closing(sqlite3.connect(path)) as writer:
        assert writer.execute("PRAGMA journal_mode=WAL").fetchone() == ("wal",)
        assert writer.execute("SELECT COUNT(*) FROM people").fetchone() == (31,)
        writer.execute("PRAGMA synchronous=NORMAL")
        commits = 0
        while not finished.is_set():
            commits += 1
            writer.execute(
                "UPDATE photos SET dominant_color=? WHERE id=72", (f"#{commits:06x}",)
            )
            writer.commit()
            started.set()
            if writer.execute("SELECT COUNT(*) FROM people").fetchone() == (1,):
                break
            finished.wait(0.001)
        print(f"Committed {commits} image metadata updates", flush=True)
        return commits


def scenario(*args):
    # Stop and close the writer before demo tears down its private profile,
    # including when a window assertion fails.
    with ThreadPoolExecutor(max_workers=1) as pool:
        finished = threading.Event()
        try:
            check_plugins(*args, pool, finished)
        finally:
            finished.set()


def check_plugins(start, job, root, profile, win, core, screens, pool, finished):
    main = win()
    assert u.GetDpiForWindow(main) == 96, "96 DPI required for fixture pixel checks"
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1420, 870, 0x14))
    if options.packages:
        # Check independent installation on the previously shipped host using
        # only its original, verified service and runtime. Never replace files
        # in the installation tree or touch a real profile.
        installed = json.loads((root / "native-v1/apps.json").read_bytes())
        for plugin in options.only or PLUGINS:
            action = "--upgrade" if plugin in installed else "--install"
            package = options.packages / f"{plugin}-2.10.4.djn"
            if not package.is_file():
                package = options.packages / f"{plugin}-2.10.3.djn"
            if not package.is_file():
                package = options.packages / f"{plugin}-2.10.2.djn"
            if not package.is_file():
                package = options.packages / f"{plugin}-2.10.1.djn"
            if not package.is_file():
                package = options.packages / f"{plugin}-2.10.0.djn"
            if not package.is_file():
                package = options.packages / f"{plugin}-2.9.3.djn"
            if not package.is_file():
                package = options.packages / f"{plugin}-2.9.2.djn"
            if not package.is_file():
                package = options.packages / f"{plugin}-2.9.1.djn"
            if not package.is_file():
                package = options.packages / f"{plugin}-2.9.0.djn"
            if not package.is_file():
                package = options.packages / f"{plugin}-2.8.2.djn"
            if not package.is_file():
                package = options.packages / f"{plugin}-2.8.0.djn"
            assert (
                waitproc(start(action, str(package.resolve(strict=True))).hp, 60000)
                == 0
            ), plugin
            updated = json.loads((root / "native-v1/apps.json").read_bytes())
            assert package.stem == f"{plugin}-" + updated[plugin]["current"]["version"]
        expect(u.PostMessageW(main, 0x111, 7, 0))
        time.sleep(0.9)
    if options.media:
        from media282 import fixture_media

        fixture_media(root, profile, options.media)
    slots = json.loads((root / "native-v1/apps.json").read_bytes())
    rows = sorted(
        (entry["current"] for entry in slots.values()), key=lambda x: x["order"]
    )
    assert len(rows) == len({a["order"] for a in rows})
    if not options.only:
        assert len(rows) == 16
    titles = {a["id"]: a["title"] for a in rows}
    r4 = slots["time-album"]["current"]["version"] in (
        "2.9.3",
        "2.10.0",
        "2.10.1",
        "2.10.2",
        "2.10.3",
        "2.10.4",
    )
    path = seed(root)
    now = dt.date.today()
    y = now.year - 12
    while True:
        try:
            date = now.replace(year=y)
        except ValueError:
            y -= 1
        else:
            break
    with closing(sqlite3.connect(path)) as db:
        # Deliberately use photos from page 2. The timeline itself will not
        # request their thumbnail IDs in its first 60-item fetch.
        db.execute(
            "UPDATE photos SET date_day=?,taken_at=taken_at-315360000 WHERE id>66",
            (str(date),),
        )
        # Old-style cache with auto-created IDs, a duplicate box on the
        # first photo, and one protected name with a similar vector.
        for i in range(1, 32):
            db.execute(
                "INSERT INTO people(id,source_id,name,is_manual) VALUES(?,'demo',?,?)",
                (i, "已命名" if i == 31 else f"人物 {i}", int(i == 31)),
            )
            db.execute(
                "INSERT INTO faces(source_id,photo_id,person_id,x,y,w,h,embedding) "
                "VALUES('demo',?,?,0.2,0.3,0.2,0.2,?)",
                (i, i, struct.pack("<fff", 1.0, i / 1000, 0.02)),
            )
        db.execute(
            "INSERT INTO faces(source_id,photo_id,person_id,x,y,w,h,embedding) "
            "SELECT source_id,photo_id,person_id,x+0.001,y,w,h,embedding FROM faces WHERE photo_id=1"
        )
        if options.album_contention:
            # Widen the read/compute window with repeated detections and
            # realistic vector sizes. Keep the same expected 31 survivors.
            db.execute(
                "UPDATE faces SET embedding=CAST(embedding || zeroblob(509*4) AS BLOB)"
            )
            db.execute(
                "INSERT INTO faces(source_id,photo_id,person_id,x,y,w,h,embedding) "
                "SELECT source_id,photo_id,person_id,x,y,w,h,embedding FROM faces "
                "CROSS JOIN (SELECT id AS n FROM photos) WHERE person_id<31"
            )
            original_faces = db.execute("SELECT COUNT(*) FROM faces").fetchone()
            assert original_faces == (2264,)
        db.commit()
        assert not set(range(67, 73)).intersection(
            x[0]
            for x in db.execute(
                "SELECT id FROM photos ORDER BY date_day DESC,taken_at DESC LIMIT 60"
            )
        )

    def select(name):
        t = time.perf_counter()
        i = list(titles).index(name)
        expect(u.PostMessageW(main, 0x111, 1001 + i * 10, 0))

        def visible():
            return next(
                (
                    h
                    for s, h in children(main).items()
                    if titles[name] in s and parent(h) == main and showing(h)
                ),
                None,
            )

        try:
            h = until(visible, 22)
        except RuntimeError:
            print("Open failed", name, list(children(main)), flush=True)
            shot(main, "open-failed-" + name)
            prompt = find("Doujiao2.Prompt", None)
            if prompt:
                shot(prompt, "error-" + name)
            for log in root.rglob("*.log"):
                print(
                    log.name,
                    log.read_text(encoding="utf-8", errors="replace")[-900:],
                    flush=True,
                )
            raise
        ping(h)
        return h, round(1000 * (time.perf_counter() - t), 2)

    def capture(h, label):
        ping(h)
        shot(h, label)
        with Image.open(screens / f"{label}.png") as im:
            assert im.getcolors(50) is None, label
            return im.copy()

    def idle_footer(frame):
        # The profile label is replaced by a progress bar while the view
        # is busy and intentionally ignores clicks.
        w, h = frame.size
        label = frame.crop((w - 190, h - 29, w - 10, h - 8))
        return sum(n for n, col in label.getcolors(5000) if min(col[:3]) < 150) > 30

    time.sleep(3)
    before = cpu_ms(job)
    time.sleep(2)
    idle_cpu = round((cpu_ms(job) - before) / 2, 2)
    results = {
        "host": memory(job, pid(main)),
        "idle": memory(job),
        "idle_cpu_ms_per_second": idle_cpu,
        "windows": {},
    }
    handles = {}
    for name in options.only or PLUGINS:
        if options.album_contention and name == "time-album":
            # Loading the source can schedule repair before People opens.
            started = threading.Event()
            writes = pool.submit(metadata_writer, path, started, finished)
            assert started.wait(5)
        h, elapsed = select(name)
        handles[name] = h
        time.sleep(3.5 if options.media and name == "screen-recorder" else 1.1)
        capture(h, name)
        before = cpu_ms(job)
        time.sleep(1)
        results["windows"][name] = {
            "show_and_ping_ms": elapsed,
            "job_cpu_ms_per_second": round(cpu_ms(job) - before, 1),
            **memory(job),
        }
        print(name, results["windows"][name], flush=True)
        if (
            name == "screen-recorder"
            and options.media
            and slots[name]["current"]["version"]
            in {"2.8.2", "2.9.0", "2.9.2", "2.10.0", "2.10.1"}
        ):

            def recorded_state(x, y, label, h=h):
                # No interaction with the top start button or device permissions.
                point(h, x, y)
                time.sleep(0.45)
                return capture(h, "recorder-" + label)

            # Media and device probing is asynchronous. Only test the layout once
            # the start control really becomes enabled on the private desktop.
            def ready(h=h):
                panel = capture(h, "recorder-ready")
                r, g, b = panel.getpixel((34, 32))[:3]
                return g > r + 75 and g > b + 15

            wait(ready, "recorder not ready", 25)
            original = capture(h, "recorder-ready")
            gif = recorded_state(160, 276, "gif")
            audio_box = (706, 110, 1110, 236)
            assert original.crop(audio_box).tobytes() != gif.crop(audio_box).tobytes()
            mp4 = recorded_state(55, 276, "mp4")
            assert original.crop(audio_box).tobytes() == mp4.crop(audio_box).tobytes()
            expanded = recorded_state(68, 576, "details")
            lower = (34, 612, 600, 709)
            assert expanded.crop(lower).tobytes() != mp4.crop(lower).tobytes()
            recorded_state(68, 576, "closed")
            print(
                "Recording controls ready, MP4/GIF options and collapsible details PASS",
                flush=True,
            )
        if name == "settings":
            hier = slots[name]["current"]["version"] in {
                "2.8.2",
                "2.9.0",
                "2.9.2",
                "2.10.0",
                "2.10.1",
                "2.10.2",
                "2.10.3",
            }
            if hier:
                wait(
                    lambda h=h: idle_footer(capture(h, "settings")),
                    "settings ready",
                    20,
                )

                def nav_click(x, y, label, h=h):
                    point(h, x, y)
                    time.sleep(0.55)
                    return capture(h, "settings-" + label)

                # Album models is the last leaf in the third group. A collapse
                # changes the tree, not the selected page or its breadcrumb.
                leaf = nav_click(88, 494, "models")
                group = nav_click(189, 348, "group-closed")
                # The clicked group keeps focus. Right and left should only
                # change its children and should preserve the current page.
                for key, label, reference in [
                    (39, "key-open", leaf),
                    (37, "key-close", group),
                ]:
                    expect(u.PostMessageW(h, 0x100, key, 1))
                    expect(u.PostMessageW(h, 0x101, key, 0xC0000001))
                    time.sleep(0.45)
                    frame = capture(h, "settings-" + label)
                    # Exclude the active leaf that had mouse-hover styling.
                    sample = (17, 405, 196, 469)
                    assert leaf.crop(sample).tobytes() != group.crop(sample).tobytes()
                    assert (
                        leaf.crop((250, 5, 670, 54)).tobytes()
                        == frame.crop((250, 5, 670, 54)).tobytes()
                    )
                    assert (
                        reference.crop(sample).tobytes() == frame.crop(sample).tobytes()
                    ), label
                closed = nav_click(155, 22, "all-closed")
                single = nav_click(185, 167, "one-open")
                restored = nav_click(62, 22, "expanded")
                title_rect = (250, 5, 670, 54)  # outside the hover tooltip shadow
                for frame in [group, closed, single, restored]:
                    assert (
                        leaf.crop(title_rect).tobytes()
                        == frame.crop(title_rect).tobytes()
                    )
                nav_box = (10, 63, 208, 676)
                assert (
                    len(
                        {
                            im.crop(nav_box).tobytes()
                            for im in [leaf, group, closed, single]
                        }
                    )
                    == 4
                )
                for im, x, y in [
                    (leaf, 170, 489),
                    (closed, 170, 178),
                    (restored, 170, 489),
                ]:
                    r, g, b = im.getpixel((x, y))[:3]
                    assert g > r + 5 and g > b, ("missing selected row", r, g, b)
                nav_click(87, 575, "version")
                print(
                    "Settings group, arrow keys, all, current leaf, breadcrumb and reopen PASS",
                    flush=True,
                )
            point(h, 57, 267 if hier else 288)
            time.sleep(0.7)
            providers = capture(h, "settings-ai")
            point(h, 344 if hier else 322, 78)
            time.sleep(0.7)
            roles = capture(h, "settings-roles")
            r, g, b = roles.getpixel((161, 262) if hier else (26, 280))[:3]
            assert g > r + 5 and g > b, "AI settings not selected"
            region = (220, 140, 720, 650)
            assert providers.crop(region).tobytes() != roles.crop(region).tobytes()
            print("AI providers and role selection PASS", flush=True)
        if name == "time-album":

            def memory_cards(h=h):
                im = capture(h, "memories")
                if not idle_footer(im):
                    return False
                colors = im.crop((0, 0, im.width, 350)).getcolors(500000)
                points = []
                for i in range(66, 72):
                    expected = colour(i)
                    if (
                        sum(
                            n
                            for n, v in colors
                            if all(abs(x - y) < 9 for x, y in zip(expected, v))
                        )
                        < 2000
                    ):
                        return False
                    points.append(expected)
                return len(points) == 6

            wait(
                memory_cards, "all six on-this-day photos outside the timeline page", 15
            )
            im = capture(h, "memories")
            locations = [
                (x, y)
                for y in range(60, 345, 4)
                for x in range(10, im.width - 10, 4)
                if all(abs(a - b) < 7 for a, b in zip(colour(71), im.getpixel((x, y))))
            ]
            assert locations
            point(h, *locations[len(locations) // 2])

            def memory_opened(h=h):
                enlarged = capture(h, "open-memory")
                return (
                    sum(
                        n
                        for n, v in enlarged.getcolors(1500000)
                        if all(abs(x - y) < 9 for x, y in zip(colour(71), v))
                    )
                    > 20000
                )

            wait(memory_opened, "selected memory preview", 12)
            expect(u.PostMessageW(h, 0x100, 27, 1))
            expect(u.PostMessageW(h, 0x101, 27, (1 << 30) | 1))
            # The close request completes asynchronously. Confirm that the
            # actual timeline is painted again before hitting the People tab.
            wait(memory_cards, "timeline after closing memory", 12)
            time.sleep(0.45)
            ping(h)
            point(h, 310, 28)

            def repaired():
                with closing(
                    sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)
                ) as db:
                    return db.execute("SELECT COUNT(*) FROM people").fetchone()[0] == (
                        1 if r4 else 2
                    )

            try:
                wait(repaired, "reconcile legacy face cache", 10)
                if options.album_contention:
                    assert writes.result(timeout=5) > 1

                # The worker commits before the view receives its next refresh.
                # Wait for just the two surviving chips without changing tabs.
                def rendered(h=h):
                    time.sleep(0.15)
                    frame = capture(h, "people")

                    def ink(left, right):
                        strip = frame.crop((left, 476, right, 507))
                        return sum(
                            n for n, col in strip.getcolors(35000) if max(col[:3]) < 150
                        )

                    if r4:
                        return ink(33, 260) > 10 and ink(806, 1100) < 10
                    return ink(33, 205) > 40 and ink(260, 1100) < 10

                wait(rendered, "show repaired groups on the People tab", 8)
            finally:
                capture(h, "people")
            with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
                assert db.execute(
                    "SELECT id FROM people WHERE name='已命名'"
                ).fetchone() == (31,)
                assert db.execute("SELECT COUNT(*) FROM faces").fetchone() == (31,)
                assert db.execute(
                    "SELECT COUNT(*) FROM cluster_backups"
                ).fetchone() == (1,)
                if options.album_contention:
                    assert db.execute(
                        "SELECT COUNT(*) FROM cluster_saved_faces"
                    ).fetchone() == original_faces
                    assert db.execute(
                        "SELECT COUNT(DISTINCT photo_id) FROM faces WHERE person_id=31"
                    ).fetchone() == (31,)
                    assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
                    assert not db.execute("PRAGMA foreign_key_check").fetchall()
            print(
                f"On-this-day thumbnails and large preview, 31 groups to {1 if r4 else 2}, no duplicate, protected name and backup PASS",
                flush=True,
            )
            point(h, 249, 28)
    expect(resize(main, 0, 0, 0, 970, 650, 0x14))
    for name in options.only or PLUGINS:
        h, elapsed = select(name)
        assert handles[name] == h, "unexpected plugin restart"
        results["windows"][name]["reselect_ms"] = elapsed
        time.sleep(0.6)
        capture(h, name + "-small")
    if len(handles) > 1:
        # Record five more warmed switches after geometry and screenshots settle.
        for _ in range(5):
            for name, original in handles.items():
                h, elapsed = select(name)
                assert h == original, "reopening a tab replaced its window"
                results["windows"][name].setdefault("switches_ms", []).append(elapsed)
                time.sleep(0.18)
        for sample in results["windows"].values():
            sample["reselect_ms"] = statistics.median(sample["switches_ms"])
    if options.appearance:
        assert profile.startswith("perf-") and root.name == profile
        library = root / "theme.json"
        assert not library.exists()
        for mode, density, size in [("dark", "relaxed", 16), ("light", "compact", 14)]:
            spec = {
                "version": 1,
                "base": mode,
                "density": density,
                "font_size": size,
                "radius": 8,
                "colors": {},
            }
            tmp = root / "temporary-theme.json"
            tmp.write_text(json.dumps({"active": spec, "saved": []}), encoding="utf8")
            tmp.replace(library)
            time.sleep(0.95)
            for name, original in handles.items():
                h, _ = select(name)
                assert h == original
                time.sleep(0.6)
                im = capture(h, name + "-" + mode)
                # Sample all backgrounds, avoiding assumptions about which
                # element (header, toolbar or navigation) owns the first row.
                histogram = im.convert("L").histogram()
                fraction = sum(histogram[:110]) / sum(histogram)
                assert fraction > 0.55 if mode == "dark" else fraction < 0.3, (
                    name,
                    mode,
                    fraction,
                )
            print(
                mode,
                density,
                size,
                "live theme on all selected windows PASS",
                flush=True,
            )
    assert not (root / "remote-assist/device.dat").exists(), (
        "opening plugin persisted device credentials"
    )
    (screens / "results.json").write_text(
        json.dumps(results, indent=2), encoding="utf-8"
    )
    print("Windows, tab reuse, small-window rendering PASS", list(results["windows"]))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    parser.add_argument("--only", nargs="+", choices=PLUGINS)
    parser.add_argument("--packages", type=Path)
    parser.add_argument("--media", type=Path)
    parser.add_argument("--appearance", action="store_true")
    parser.add_argument(
        "--album-contention",
        action="store_true",
        help="commit image metadata while loading the album and repairing old groups",
    )
    options = parser.parse_args()
    options.screens.mkdir(exist_ok=True, parents=True)
    sys.argv[:] = [
        sys.argv[0],
        str(options.core),
        "--screens",
        str(options.screens.resolve()),
    ]
    demo(options.core.resolve(), [], options.screens.resolve(), scenario, ("--center",))
