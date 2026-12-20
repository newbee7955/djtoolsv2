"""Time the real sidebar notification and the first visible page separately at 96 DPI."""

import json
import os
import argparse
import time
from pathlib import Path

from run import demo, find, wait
from paired import APPS, FIRST, BUTTON, capture, sample, until_pixel
from tabs import box, children, control, ping, send, showing, title


def measure(start, job, root, profile, win, core, data):
    main = win()
    bar = control(main, 100)
    wait(lambda: showing(main) and bar and send(bar, 0x18B, 0, 0) in (8,12), "sidebar", 45)
    for name in ("knowledge-base", "system-services" if (core.parent / "dj-services.exe").is_file() else "settings"):
        key = "Doujiao2.Native." + profile + "." + name
        wait(lambda: find(key, None), "background controller", 60)
        ping(find(key, None))
    index = json.loads((root / "native-v1/apps.json").read_bytes())
    rows = sorted((r["current"] for r in index.values()), key=lambda row: row["order"])
    # Compare like for like across versions. Indices must remain those of the
    # actual sidebar, even if a future release reorders the four newer apps.
    baseline = {*APPS, "dev-toys", "file-workspace", "video-downloader", "samba-manager", "time-album"}
    positions = [i for i, row in enumerate(rows) if row["id"] in baseline]
    assert len(positions) == len(baseline)
    assert not children(main)
    time.sleep(0.45)
    data["opened"] = []
    for shift in range(len(positions)):
        i = positions[(data["round"] - 1 + shift) % len(positions)]
        name = rows[i]["id"]
        label = rows[i]["title"]
        assert send(bar, 0x186, i, 0) == i
        begin = time.perf_counter()
        # A list box normally notifies the parent synchronously with LBN_SELCHANGE.
        send(main, 0x111, 100 | (1 << 16), bar)
        handled = time.perf_counter()
        # WM_COMMAND queues work for the outer loop. The time until it
        # returns does not measure the availability of the UI thread.
        probes = []
        while True:
            if data.get("probe"):
                tick = time.perf_counter()
                ping(main)
                probes.append(round((time.perf_counter() - tick) * 1000, 3))
            selected = next(
                (
                    h
                    for s, h in children(main).items()
                    if label in s and showing(h) and label in title(main)
                ),
                None,
            )
            if selected:
                break
            assert time.perf_counter() - begin < 55, name
            time.sleep(0.005)
        with capture(selected) as color:
            # Both API 2 pages have a filled action button in the upper right.
            point = (
                FIRST[APPS.index(name)]
                if name in APPS
                else (box(selected)[0] - 32, 27, BUTTON)
            )
            until_pixel(color, *point)
            visible = time.perf_counter()
        item = dict(
            plugin=name,
            handler_ms=round(1000 * (handled - begin), 3),
            visible_ms=round(1000 * (visible - begin), 3),
        )
        if probes:
            item["ping_ms"] = probes
            print(name, "ping peak", max(probes), flush=True)
        data["opened"].append(item)
        print(name, item["handler_ms"], item["visible_ms"], flush=True)
        time.sleep(0.4)
    assert len(children(main)) == 8
    data["all"] = sample(job)


if __name__ == "__main__":
    os.environ.pop("DJ_BENCH_TIMING", None)
    parser = argparse.ArgumentParser()
    parser.add_argument("dest", type=Path)
    parser.add_argument("core", type=Path, nargs=2)
    parser.add_argument(
        "--probe",
        action="store_true",
        help="two extra paired rounds with WM_NULL probes",
    )
    args = parser.parse_args()
    cores = [p.resolve(strict=True) for p in args.core]
    with args.dest.open("x", encoding="utf8") as output:
        for n in range(2 if args.probe else 5):
            for exe in cores[:: 1 if n % 2 == 0 else -1]:
                record = dict(version=exe.parent.name, round=n + 1)
                if args.probe:
                    record["probe"] = True
                print(record, flush=True)
                demo(exe, [], record, measure, ())
                output.write(json.dumps(record) + "\n")
                output.flush()
