"""Compare a previous portable build with this release in temporary profiles."""

import json
import statistics
import sys
import time
from pathlib import Path

from run import demo, find, memory, wait
from tabs import children, pid


def measure(start, job, root, profile, win, core, results):
    def actor(name):
        return find(f"Doujiao2.Native.{profile}.{name}", None)

    current = (core.parent / "dj-services.exe").exists()
    worker = "system-services" if current else "settings"
    wait(lambda: actor(worker), "background worker " + worker, 45)
    time.sleep(3)
    assert not children(win())
    if current:
        assert not actor("settings")
    host, service = pid(win()), pid(actor(worker))
    measurements = []
    for _ in range(5):
        sample = memory(job)
        sample["core_private_mib"] = memory(job, host)["private_mib"]
        sample["service_private_mib"] = memory(job, service)["private_mib"]
        measurements.append(sample)
    row = {k: statistics.median(s[k] for s in measurements) for k in measurements[0]}
    results.append(row)
    print(core.parent.name, json.dumps(row), flush=True)


if __name__ == "__main__":
    versions = [Path(p).resolve(strict=True) for p in sys.argv[1:]]
    assert len(versions) == 2
    results = {core: [] for core in versions}
    for trial in range(3):
        for core in versions[:: (-1 if trial % 2 else 1)]:
            demo(core, [], results[core], measure)
    for core, rows in results.items():
        print(
            core.parent.name,
            "bytes",
            core.stat().st_size,
            "median",
            json.dumps({k: statistics.median(s[k] for s in rows) for k in rows[0]}),
        )
