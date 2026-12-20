"""Private desktop benchmark, synthetic fixture only. Sample only PIDs in the private Job."""

import ctypes as c
import json
import os
import sqlite3
import sys
import threading
import time
from pathlib import Path
from types import SimpleNamespace

import album
import samba13
from PIL import Image
from run import B, H, P, close, demo, expect, fn, k, u, w, wait
from tabs import children, parent, pid, ping, point, shot, showing

D = w.DWORD
N = c.c_size_t
APPS = [
    "file-workspace",
    "markdown-editor",
    "knowledge-base",
    "dev-toys",
    "video-downloader",
    "time-album",
    "samba-manager",
    "remote-assist",
    "object-storage",
    "video-analyzer",
    "screen-recorder",
    "settings",
]


class Ram(c.Structure):
    _fields_ = [("cb", D), ("faults", D)] + [
        (i, N) for i in ["peak_ws", "ws", "a", "b", "c", "d", "page", "peak", "private"]
    ]


def sample(job):
    ids = (N * 256)()
    expect(
        fn(k, "QueryInformationJobObject", B, H, D, P, D, P)(
            job, 3, ids, c.sizeof(ids), None
        )
    )
    n = c.cast(ids, c.POINTER(D))[1]
    assert n < 255
    buf = (N * 131073)()
    stats = {}
    for p in ids[1 : n + 1]:
        h = fn(k, "OpenProcess", H, D, B, D)(0x0410, False, p)
        if not h:
            continue
        try:
            v = Ram()
            v.cb = c.sizeof(v)
            clock = (c.c_uint64 * 4)()
            if not fn(k, "K32GetProcessMemoryInfo", B, H, P, D)(h, c.byref(v), v.cb):
                continue
            if not fn(k, "GetProcessTimes", B, H, P, P, P, P)(
                h, *(c.byref(clock, i * 8) for i in range(4))
            ):
                continue
            path = c.create_unicode_buffer(2048)
            if not fn(k, "QueryFullProcessImageNameW", B, H, D, P, P)(
                h, 0, path, c.byref(D(2048))
            ):
                continue
            file = Path(path.value)
            label = (
                file.name if file.name != "app.exe" else file.parents[1].name + "/svc"
            )
            if not fn(k, "K32QueryWorkingSet", B, H, P, D)(h, buf, c.sizeof(buf)):
                if c.get_last_error() != 24:
                    continue
                buf = (N * (buf[0] + 65537))()
                expect(fn(k, "K32QueryWorkingSet", B, H, P, D)(h, buf, c.sizeof(buf)))
            # PSAPI_WORKING_SET_BLOCK.Shared is bit 8. Exclude shareable pages.
            private = sum(1 for item in buf[1 : buf[0] + 1] if not item & 256)
            stats[str(p)] = [
                label,
                private / 256,
                v.private / 1048576,
                (clock[2] + clock[3]) / 10000,
                v.peak_ws / 1048576,
                v.peak / 1048576,
            ]
        finally:
            close(h)
    return stats


def wheel(h, n, x=410, y=525):
    pt = w.POINT(x, y)
    expect(fn(u, "ClientToScreen", B, H, c.POINTER(w.POINT))(h, c.byref(pt)))
    expect(u.PostMessageW(h, 0x200, 0, (y << 16) | x))
    for _ in range(abs(n)):
        expect(
            u.PostMessageW(
                h,
                0x20A,
                ((120 if n > 0 else -120) & 65535) << 16,
                (pt.y << 16) | (pt.x & 65535),
            )
        )
        time.sleep(0.064)


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert root.name.startswith("perf-") and u.GetDpiForWindow(main) == 96
    expect(
        fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)(
            main, 0, 0, 0, 1420, 870, 0x14
        )
    )
    slots = json.loads((root / "native-v1/apps.json").read_bytes())
    apps = {
        x["current"]["id"]: x["current"]["title"]
        for x in sorted(slots.values(), key=lambda a: a["current"]["order"])
    }
    if "clipboard-history" in APPS:
        from lists14 import seed

        seed(root, profile)
    album.seed(root)
    path = root / "time-album/album.db"
    with sqlite3.connect(path) as db:
        for i in range(72):
            name = f"sample-{i:02d}.png"
            pic = root.parents[2] / "album-samples" / name
            with Image.open(pic) as im:
                im.resize((1920, 1280)).save(pic)
            db.execute(
                "update photos set width=1920,height=1280,size_bytes=? where rel_key=?",
                (pic.stat().st_size, name),
            )
    db.close()
    began = time.monotonic()
    phase = "idle"
    labels = {}
    events = []
    timings = {}
    stop = threading.Event()

    def save():
        (screens / "bench.json").write_text(
            json.dumps(
                {
                    "labels": labels,
                    "events": events,
                    "timings": timings,
                    "cpus": os.cpu_count(),
                    "version": (core.parent / "version.txt").read_text(),
                    "packages": {
                        name: row["current"]["version"] for name, row in slots.items()
                    },
                }
            ),
            encoding="utf8",
        )

    def record():
        while not stop.is_set():
            mark = phase
            now = time.monotonic()
            stats = sample(job)
            events.append([round(now - began, 4), mark, stats])
            stop.wait(0.4)

    thread = threading.Thread(target=record, daemon=True)
    thread.start()

    def mark(key):
        nonlocal phase
        phase = key
        save()
        print(key, round(time.monotonic() - began, 2), flush=True)

    def active(name):
        return next(
            (
                h
                for title, h in children(main).items()
                if apps[name] in title and parent(h) == main and showing(h)
            ),
            None,
        )

    def select(name, kind):
        t = time.perf_counter()
        expect(u.PostMessageW(main, 0x111, 1001 + list(apps).index(name) * 10, 0))
        while not (h := active(name)):
            if time.perf_counter() - t > 25:
                raise AssertionError((name, children(main)))
            time.sleep(0.003)
        ping(h)
        timings.setdefault(kind, {}).setdefault(name, []).append(
            round((time.perf_counter() - t) * 1000, 2)
        )
        labels[str(pid(h))] = name + "/ui"
        return h

    try:
        time.sleep(4)
        mark("album")
        h = select("time-album", "open")
        time.sleep(3)
        shot(h, "first")
        for _ in range(3):
            wheel(h, -22)
            time.sleep(0.4)
            wheel(h, 26)
            time.sleep(0.4)
        mark("large")
        for x in [93, 261, 429]:
            point(h, x, 500)
            time.sleep(1.2)
            shot(h, "zoom-" + str(x))
            with Image.open(screens / f"zoom-{x}.png") as frame:
                index = 5 - (x - 93) // 168
                assert all(
                    album.near(frame, sx, sy, album.colour(index))
                    for sx in (275, 436, 590)
                    for sy in (312, 421)
                ), ("missing preview", index)
            expect(u.PostMessageW(h, 0x100, 27, 1))
            expect(u.PostMessageW(h, 0x101, 27, 0xC0000001))
            time.sleep(0.55)
        mark("album-return")
        time.sleep(3)
        mark("samba")
        samba13.options = SimpleNamespace(
            upgrade=None,
            fixture=Path("target/release/examples/fixture13.exe"),
            media=Path("build/media-tools/ffmpeg.exe"),
        )

        def stamp(hwnd, name):
            labels[str(pid(hwnd))] = "samba-manager/ui"
            if name == "samba-grid":
                mark("grid")
            if name == "samba-list":
                mark("list")
            shot(hwnd, name)

        samba13.shot = stamp
        samba13.scenario(start, job, root, profile, win, core, screens)
        mark("open")
        for name in APPS:
            if name in ["samba-manager", "time-album"]:
                continue
            select(name, "open")
            time.sleep(0.65)
        mark("warm")
        for _ in range(3):
            for name in APPS:
                select(name, "warm")
                time.sleep(0.2)
        mark("hidden")
        time.sleep(15)
        mark("quiet")
        time.sleep(10)
        mark("sleep")
        time.sleep(44)
        mark("resume")
        for name in APPS:
            view = select(name, "resume")
            time.sleep(0.42)
            if name in ["time-album", "settings", "samba-manager"]:
                shot(view, "resume-" + name)
        mark("close")
        target = select("screen-recorder", "before-close")
        expect(u.PostMessageW(target, 0x10, 0, 0))
        wait(lambda: not u.IsWindow(target), "recorder remained open", 15)
        time.sleep(1)
        select("screen-recorder", "reopen")
        time.sleep(2)
        assert thread.is_alive()
        mark("done")
    finally:
        stop.set()
        thread.join()
        save()
    print(f"{len(APPS)}-application bench completed", flush=True)


if __name__ == "__main__":
    if sys.argv[3:] == ["--all"]:
        APPS[-1:-1] = [
            "clipboard-history",
            "lan-transfer",
            "image-editor",
            "drop-shelf",
        ]
    elif sys.argv[3:]:
        raise SystemExit("Usage: memory14.py path/to/dj-core.exe new-directory [--all]")
    core = Path(sys.argv[1]).resolve(strict=True)
    out = Path(sys.argv[2]).resolve()
    out.mkdir(exist_ok=False, parents=True)
    sys.argv[:] = [sys.argv[0], str(core), "--screens", str(out)]
    demo(core, [], out, scenario, ("--center",))
