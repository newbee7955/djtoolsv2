"""Verify hidden album preview and connected Samba grid resume on the same HWND."""

import argparse
import ctypes as c
import json
import sqlite3
import time
from pathlib import Path
from types import SimpleNamespace

import album
import samba13
from memory14 import sample
from PIL import Image
from run import B, H, demo, expect, fn, u, w, wait
from tabs import capture, children, pid, ping, point, shot, showing


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert u.GetDpiForWindow(main) == 96
    expect(
        fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)(
            main, 0, 0, 0, 1420, 870, 0x14
        )
    )
    apps = json.loads((root / "native-v1/apps.json").read_bytes())
    ids = sorted(apps, key=lambda n: apps[n]["current"]["order"])

    def select(name):
        expect(u.PostMessageW(main, 0x111, 1001 + ids.index(name) * 10, 0))

        def active():
            return next(
                (
                    h
                    for title, h in children(main).items()
                    if apps[name]["current"]["title"] in title and showing(h)
                ),
                None,
            )

        wait(active, name, 35)
        ping(active())
        return active()

    def recover(h, name, check):
        before = time.monotonic()
        for attempt in range(30):
            time.sleep(0.12)
            ping(h)
            shot(h, name)
            with Image.open(screens / (name + ".png")) as im:
                if check(im):
                    print(name, round(time.monotonic() - before, 3), "PASS", flush=True)
                    return
        raise AssertionError(name)

    db = album.seed(root)
    with sqlite3.connect(db) as con:
        for i in range(6):
            name = f"sample-{i:02d}.png"
            path = root.parents[2] / "album-samples" / name
            with Image.open(path) as im:
                im.resize((1920, 1280)).save(path)
            con.execute(
                "update photos set width=1920,height=1280,size_bytes=? where rel_key=?",
                (path.stat().st_size, name),
            )
    con.close()
    a = select("time-album")
    recover(a, "before", lambda im: album.near(im, 93, 500, album.colour(5)))
    point(a, 93, 500)

    def picture(im):
        return all(
            album.near(im, x, y, album.colour(5))
            for x in (275, 436, 590)
            for y in (312, 421)
        )

    recover(a, "large", picture)
    time.sleep(0.9)
    results = {}

    def measure(name, h):
        rows = sample(job)
        row = rows[str(pid(h))]
        results[name] = row[1:3]
        print(name, [round(x, 2) for x in row[1:3]], flush=True)

    measure("large-active", a)
    samba13.options = SimpleNamespace(
        upgrade=None,
        fixture=Path("target/release/examples/fixture13.exe"),
        media=args.media,
    )
    done = False

    def colored(im):
        colors = im.crop((250, 95, im.width, 700)).convert("RGB").getcolors(1000000)
        red = sum(n for n, (r, g, b) in colors if r > 200 and g < 60 and b < 60)
        blue = sum(n for n, (r, g, b) in colors if b > 200 and r < 60 and g < 60)
        return min(red, blue) > 6000

    def timed_switch(plugin, target, check, label):
        assert not showing(target)
        started = time.perf_counter()
        expect(u.PostMessageW(main, 0x111, 1001 + ids.index(plugin) * 10, 0))
        while not showing(target):
            assert time.perf_counter() - started < 8, label
            time.sleep(0.003)
        ping(target)
        responsive = time.perf_counter() - started
        while time.perf_counter() - started < 8:
            image = capture(target)
            elapsed = time.perf_counter() - started
            if image is not None and check(image):
                ms = [round(s * 1000, 2) for s in (responsive, elapsed)]
                results.setdefault("response_and_frame_ms", {})[label] = ms
                print(label, ms, "PASS", flush=True)
                image.save(screens / (label + ".png"))
                time.sleep(0.68)
                return
            time.sleep(0.015)
        raise AssertionError(label)

    def intercept(h, name):
        nonlocal done
        shot(h, name)
        if done or name != "samba-grid":
            return
        with Image.open(screens / "samba-grid.png") as im:
            if not colored(im):
                return
        done = True
        measure("grid-active", h)
        if args.cycles:
            for index in range(1, args.cycles + 1):
                expect(u.PostMessageW(main, 0x111, 11, 0))
                wait(lambda: not showing(h) and not showing(a), "both hidden")
                time.sleep(15)
                measure(f"large-hidden-{index}", a)
                measure(f"grid-hidden-{index}", h)
                for mode in ("resume", "warm"):
                    timed_switch("time-album", a, picture, f"{mode}-album-{index}")
                    timed_switch("samba-manager", h, colored, f"{mode}-grid-{index}")
            return
        expect(u.PostMessageW(main, 0x111, 11, 0))
        wait(lambda: not showing(h) and not showing(a), "both hidden")
        time.sleep(15)
        shot(main, "idle")
        measure("large-hidden", a)
        measure("grid-hidden", h)
        assert select("time-album") == a
        recover(a, "large-resumed", picture)
        time.sleep(0.7)
        measure("large-resumed", a)
        assert select("samba-manager") == h
        recover(h, "grid-resumed", colored)
        measure("grid-resumed", h)

    samba13.shot = intercept
    samba13.scenario(start, job, root, profile, win, core, screens)
    assert done
    (screens / "idle.json").write_text(json.dumps(results, indent=2), encoding="utf8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    parser.add_argument("--cycles", type=int, choices=range(1, 11))
    parser.add_argument(
        "--media",
        type=Path,
        default=Path("build/media-tools/ffmpeg.exe"),
        help="test ffmpeg.exe for the isolated Samba fixture",
    )
    args = parser.parse_args()
    screens = args.screens.resolve()
    screens.mkdir(exist_ok=True, parents=True)
    demo(args.core.resolve(strict=True), [], screens, scenario, ("--center",))
