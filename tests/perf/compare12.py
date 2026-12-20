"""Interleave two complete releases. Each sample uses a fresh private desktop."""

import json
import statistics
import sys
import time
from pathlib import Path

from run import demo, find, memory, waitproc
from tabs import children, control, pid, ping, showing, title


def until(fn, timeout=40):
    end = time.perf_counter() + timeout
    while time.perf_counter() < end:
        result = fn()
        if result:
            return result
        time.sleep(0.003)
    raise RuntimeError(f"Window still not ready after {timeout}s")


def elapsed(begin):
    return (time.perf_counter() - begin) * 1000


def median(rows):
    return {k: round(statistics.median(row[k] for row in rows), 2) for k in rows[0]}


def measure(core):
    record = {"core_bytes": core.stat().st_size}

    def startup(win, begin, init_ms, installed_bytes, profile):
        main = until(lambda: win() if win() and showing(win()) else None)
        until(lambda: showing(control(main, 100)))
        ping(main)
        record.update(
            center_ms=elapsed(begin), install_ms=init_ms, profile_bytes=installed_bytes
        )

    def scenario(start, job, root, profile, win, core, samples):
        main = win()
        catalog = json.loads((root / "native-v1/apps.json").read_bytes())
        assert len(catalog) == 12
        until(lambda: find(f"Doujiao2.Native.{profile}.system-services", None))
        time.sleep(3)
        assert not children(main)
        assert not find(f"Doujiao2.Native.{profile}.settings", None)
        record["core_idle_mib"] = median([memory(job, pid(main)) for _ in range(3)])[
            "private_mib"
        ]
        record["group_idle_mib"] = median([memory(job) for _ in range(3)])[
            "private_mib"
        ]
        ids = ["file-workspace", "dev-toys"]
        views = {}

        def activate(app):
            label = catalog[app]["current"]["title"]

            def active():
                if label not in title(main):
                    return None
                return next(
                    (
                        h
                        for name, h in children(main).items()
                        if label in name and showing(h)
                    ),
                    None,
                )

            before = time.perf_counter()
            cli = start("--open", app)
            h = until(active)
            ping(h)
            duration = elapsed(before)
            assert waitproc(cli.hp, 30000) == 0
            assert views.setdefault(app, h) == h
            return duration

        for name in ids:
            record[name + "_ms"] = activate(name)
            time.sleep(0.85)
        record["group_two_mib"] = median([memory(job) for _ in range(3)])["private_mib"]
        timings = []
        for app in ids * 6:
            timings.append(activate(app))
            time.sleep(0.18)
        record["switch_ms"] = statistics.median(timings)
        record["max_switch_ms"] = max(timings)
        record["core_two_mib"] = memory(job, pid(main))["private_mib"]

    demo(
        core, [], scenario=scenario, launch_args=("--center",), observe_startup=startup
    )
    return record


if __name__ == "__main__":
    versions = [Path(p).resolve(strict=True) for p in sys.argv[1:]]
    assert len(set(versions)) == len(versions) == 2
    results = {path: [] for path in versions}
    for i in range(3):
        for path in versions[:: 1 if i % 2 == 0 else -1]:
            stats = measure(path)
            results[path].append(stats)
            print(
                path.parent.name,
                "round",
                i + 1,
                json.dumps(median([stats])),
                flush=True,
            )
    for path, rows in results.items():
        print(path.parent.name, "median", json.dumps(median(rows)), flush=True)
