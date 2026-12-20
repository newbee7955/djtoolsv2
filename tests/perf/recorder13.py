"""Local FFmpeg encoder comparison on generated content. No desktop or sound capture."""
import ctypes as c
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

if os.name != "nt":
    raise SystemExit("Windows x64 required")
exe = Path(sys.argv[1]).resolve(strict=True)
kernel = c.WinDLL("kernel32", use_last_error=True)
DWORD, SIZE = c.c_uint32, c.c_size_t


class Stats(c.Structure):
    _fields_ = [("cb", DWORD), ("faults", DWORD), ("peak", SIZE), ("remaining", SIZE * 7)]


def measure(out, current):
    # Same input for both parameter sets. The legacy app is never launched.
    args = [
        str(exe), "-hide_banner", "-nostdin", "-loglevel", "error", "-n",
        "-f", "lavfi", "-i", "testsrc2=duration=4:size=1280x720:rate=30,format=bgra", "-an",
    ]
    if current:
        args += ["-filter_threads", "2", "-fps_mode", "cfr"]
    args += ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "ultrafast",
             "-tune", "zerolatency", "-crf", "20"]
    args += ["-threads", "4"] if current else ["-movflags", "+faststart"]
    start = time.perf_counter()
    with subprocess.Popen(
        args + [str(out)], cwd=exe.parent, creationflags=subprocess.CREATE_NO_WINDOW,
        env={k: v for k, v in os.environ.items() if k.upper() != "FFREPORT"},
    ) as job:
        if job.wait(timeout=45):
            raise RuntimeError("FFmpeg failed")
        elapsed = time.perf_counter() - start
        handle = c.c_void_p(int(job._handle))
        mem = Stats()
        mem.cb = c.sizeof(mem)
        if not kernel.K32GetProcessMemoryInfo(handle, c.byref(mem), mem.cb):
            raise c.WinError(c.get_last_error())
        times = [c.c_uint64() for _ in range(4)]
        if not kernel.GetProcessTimes(handle, *(c.byref(t) for t in times)):
            raise c.WinError(c.get_last_error())
    return dict(
        elapsed_ms=round(elapsed * 1000, 1),
        cpu_ms=round((times[2].value + times[3].value) / 10000, 1),
        peak_mib=round(mem.peak / 1048576, 2),
        size_bytes=out.stat().st_size,
    )


samples = {"1.x-args": [], "2.x-args": []}
with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[2] / "build") as td:
    for i in range(4):
        for current in [i % 2, 1 - i % 2]:
            path = Path(td) / f"test-{i}-{current}.mp4"
            sample = measure(path, current)
            if i:
                samples[list(samples)[current]].append(sample)
print(json.dumps(dict(
    samples=samples, median={k: {name: statistics.median(item[name] for item in rows)
                               for name in rows[0]} for k, rows in samples.items()},
), indent=2))
