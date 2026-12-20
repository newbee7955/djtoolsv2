"""Measure signed release builds. Run each job on its own private Windows desktop."""

import ctypes as c
from ctypes import wintypes as w
from contextlib import contextmanager
import argparse
import json
import os
import statistics
import time
from pathlib import Path
from run import find, demo, memory, u, expect, waitproc, fn, H, B
from tabs import control, send, box, children, showing, ping, title

APPS = ["knowledge-base", "markdown-editor", "settings"]
LABELS = ["知识库", "Markdown 编辑器", "应用设置"]
# Client coordinates at 96 DPI. Left padding of the active control, away from text.
# Click positions lie inside the same two controls.
ACTIVE = 0xEAF4E4
BUTTON = 0x557814
FIRST = [(168, 18, ACTIVE), (24, 110, BUTTON), (24, 56, ACTIVE)]
SPOTS = [
    [(168, 18, 195, 22), (102, 18, 122, 22)],
    [(24, 69, 40, 77), (71, 69, 90, 77)],
    [(24, 56, 72, 68), (24, 102, 70, 111)],
]
g = c.WinDLL("gdi32")
get_dc = fn(u, "GetDC", H, H)
release = fn(u, "ReleaseDC", c.c_int, H, H)
new_dc = fn(g, "CreateCompatibleDC", H, H)
new_image = fn(g, "CreateCompatibleBitmap", H, H, c.c_int, c.c_int)
select = fn(g, "SelectObject", H, H, H)
destroy = fn(g, "DeleteObject", B, H)
free = fn(g, "DeleteDC", B, H)
paint = fn(u, "PrintWindow", B, H, H, w.UINT)
pixel = fn(g, "GetPixel", w.DWORD, H, c.c_int, c.c_int)


@contextmanager
def capture(h):
    assert u.GetDpiForWindow(h) == 96, "Requires 96 DPI"
    width, height = box(h)
    src = expect(get_dc(h))
    dc = expect(new_dc(src))
    bmp = expect(new_image(src, width, height))
    old = expect(select(dc, bmp))

    def color(x, y):
        expect(paint(h, dc, 3))
        return pixel(dc, x, y)

    try:
        yield color
    finally:
        select(dc, old)
        destroy(bmp)
        free(dc)
        release(h, src)


def until_pixel(color, x, y, want):
    start = time.perf_counter()
    while True:
        current = color(x, y)
        if current == want:
            return
        if time.perf_counter() - start > 12:
            raise AssertionError((x, y, hex(want), hex(current)))
        time.sleep(0.002)


def sample(job):
    samples = [memory(job) for _ in range(3)]
    return {k: statistics.median(s[k] for s in samples) for k in samples[0]}


def measure(start, job, root, profile, win, core, options):
    main = win()
    record = dict(
        startup=options.startup,
        version=core.parent.name,
        round=options.round,
        idle=sample(job),
        opened=[],
    )
    order = options.order
    handles = []
    for index in order:
        name = APPS[index]

        def panel():
            return next(
                (
                    h
                    for s, h in children(main).items()
                    if LABELS[index] in s and showing(h) and box(h)[0] > 650
                ),
                None,
            )

        t = time.perf_counter()
        launcher = start("--open", name)
        end = t + 45
        while not panel():
            assert time.perf_counter() < end, name
            time.sleep(0.005)
        h = panel()
        handles.append(h)
        with capture(h) as color:
            until_pixel(color, *FIRST[index])
            ms = (time.perf_counter() - t) * 1000
            assert waitproc(launcher.hp, 45000) == 0
            time.sleep(0.5)
            result = dict(plugin=name, start_ms=round(ms, 3), **sample(job))
            if index == 1:
                doc_start = time.perf_counter()
                for msg, flag in [(0x200, 0), (0x201, 1), (0x202, 0)]:
                    expect(u.PostMessageW(h, msg, flag, (115 << 16) | 42))
                expect(u.PostMessageW(h, 0x200, 0, (420 << 16) | 660))
            x, y, *_ = SPOTS[index][0]
            until_pixel(color, x, y, ACTIVE)
            if index == 1:
                result["new_ms"] = round(1000 * (time.perf_counter() - doc_start), 3)
            time.sleep(0.3)
            probes = []
            samples = []
            for n in range(options.actions + 2):
                x, y, cx, cy = SPOTS[index][1 - n % 2]
                pos = (cy << 16) | cx
                t = time.perf_counter()
                no_change = color(x, y)
                assert no_change != ACTIVE, (name, n, x, y)
                probes.append((time.perf_counter() - t) * 1000)
                t = time.perf_counter()
                for msg, flag in [(0x200, 0), (0x201, 1), (0x202, 0)]:
                    expect(u.PostMessageW(h, msg, flag, pos))
                expect(u.PostMessageW(h, 0x200, 0, (420 << 16) | 660))
                until_pixel(color, x, y, ACTIVE)
                elapsed = (time.perf_counter() - t) * 1000
                if n >= 2:
                    samples.append(round(elapsed, 3))
                time.sleep(0.095)
            result.update(
                actions_ms=samples, read_ms=round(statistics.median(probes), 3)
            )
            record["opened"].append(result)
            print(
                name,
                round(ms, 2),
                round(result["private_mib"], 2),
                statistics.median(samples),
                flush=True,
            )
    record["all"] = sample(job)
    # Exercise the visible host tab buttons too. A switch counts only after
    # the same view is visible again with its prior selection intact.
    switches = []
    for j in range(15):
        pos = j % 3
        h = handles[pos]
        target = control(main, 300 + 2 * pos)
        assert target and showing(target) and not showing(h)
        index = order[pos]
        with capture(h) as color:
            t = time.perf_counter()
            send(target, 0xF5, 0, 0)
            while not (showing(h) and LABELS[index] in title(main)):
                assert time.perf_counter() - t < 10, (title(main), LABELS[index])
                time.sleep(0.002)
            x, y, *_ = SPOTS[index][0]
            until_pixel(color, x, y, ACTIVE)
            if j >= 3:
                switches.append(round(1000 * (time.perf_counter() - t), 3))
        time.sleep(0.095)
    record["switch_ms"] = switches
    options.record = record


if __name__ == "__main__":
    os.environ.pop("DJ_BENCH_TIMING", None)
    args = argparse.ArgumentParser()
    args.add_argument("dest", type=Path)
    args.add_argument("core", type=Path, nargs="+")
    args.add_argument("--rounds", type=int, default=6)
    args.add_argument("--actions", type=int, default=16)
    options = args.parse_args()
    with options.dest.open("x", encoding="utf8") as out:
        for i in range(options.rounds):
            options.order = [(i + j) % 3 for j in range(3)]
            options.round = i + 1
            for core in options.core[:: 1 if i % 2 == 0 else -1]:
                print(core.parent.name, i + 1, flush=True)

                def host_ready(win, begin, init_ms, installed_bytes, profile):
                    while time.perf_counter() - begin < 45:
                        h = win()
                        if (
                            h
                            and showing(h)
                            and send(control(h, 100), 0x18B, 0, 0) == 5
                            and showing(control(h, 11))
                        ):
                            options.startup = {
                                "init_ms": round(init_ms, 3),
                                "installed_bytes": installed_bytes,
                                "main_ms": round(
                                    1000 * (time.perf_counter() - begin), 3
                                ),
                            }
                            for plugin in ("knowledge-base", "settings"):
                                key = "Doujiao2.Native." + profile + "." + plugin
                                while not (service := find(key, None)):
                                    assert time.perf_counter() - begin < 60, (
                                        "service not ready"
                                    )
                                    time.sleep(0.005)
                                ping(service)
                            options.startup["background_ms"] = round(
                                1000 * (time.perf_counter() - begin), 3
                            )
                            return
                        time.sleep(0.005)
                    raise TimeoutError("launcher never became visible")

                demo(core.resolve(), [], options, measure, (), host_ready)
                out.write(json.dumps(options.record) + "\n")
                out.flush()
