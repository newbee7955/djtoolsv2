"""Compare two real renderer processes to two API 2 windows in one test build."""

import argparse
import ctypes as c
import json
import statistics
import time
from pathlib import Path

from memory14 import sample
from run import B, H, demo, expect, fn, u, w, wait, waitproc
from tabs import pid, ping, title


def scenario(start, job, root, profile, win, core, out):
    assert profile.startswith("perf-")
    place = fn(u, "ShowWindow", B, H, c.c_int)
    results = []
    for mode in ("apart", "together", "together", "apart", "apart", "together"):
        shared = mode == "together"
        processes = [
            start("--surface-pair-test", arg, application=args.probe.resolve())
            for arg in (("ab",) if shared else ("a", "b"))
        ]
        ids = {proc.pid for proc in processes}
        windows = {}

        def visit(h, _, ids=ids, windows=windows):
            if pid(h) in ids and "paired-ui-" in title(h):
                windows[title(h).split("paired-ui-")[1][0]] = h
            return True

        def ready(windows=windows, visit=visit):
            expect(u.EnumWindows(c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)(visit), 0))
            return set(windows) == {"a", "b"}

        wait(ready, "two test renderers", 25)
        a, b = windows["a"], windows["b"]
        assert (pid(a) == pid(b)) == shared
        time.sleep(0.75)
        place(b, 0)
        latency = []
        for index in range(16):
            show, hide = (a, b) if index % 2 else (b, a)
            begin = time.perf_counter()
            place(hide, 0)
            place(show, 8)
            ping(show)
            latency.append(round((time.perf_counter() - begin) * 1000, 2))
            time.sleep(0.12)
        time.sleep(1.2)
        records = []
        for i in range(4):
            data = sample(job)
            records.append([sum(data[str(p)][j] for p in ids) for j in (1, 2)])
            time.sleep(0.28)
        row = {
            "mode": mode,
            "processes": len(ids),
            "pws": round(statistics.median(v[0] for v in records), 2),
            "commit": round(statistics.median(v[1] for v in records), 2),
            "latency": statistics.median(latency),
        }
        print(row, flush=True)
        results.append(row)
        expect(u.PostMessageW(b, 0x10, 0, 0))
        wait(lambda b=b: not u.IsWindow(b), "one window closed", 10)
        ping(a)
        expect(u.PostMessageW(a, 0x10, 0, 0))
        assert all(waitproc(proc.hp, 12000) == 0 for proc in processes)
    out.write_text(json.dumps(results, indent=2), encoding="utf8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("probe", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    demo(args.core.resolve(strict=True), [], args.out, scenario, ("--center",))
