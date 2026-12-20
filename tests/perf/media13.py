"""Compare the two recorder MP4 output paths on the same synthetic video.
Needs Node with built-in TS support, Windows and one test FFmpeg. The input is
always lavfi. No desktop, camera, sound or previous profile is opened.
"""

import ctypes as c
import json
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

PROJECT = Path(__file__).resolve().parents[2]


def output_args():
    old = PROJECT.parent / "apps/host/src/main/services/screen-recording-core.ts"
    code = f"""
import {{ normalizeRecordingOptions, buildGdiGrabArgs }} from {json.dumps(old.as_uri())}
const opt=normalizeRecordingOptions({{fps:24,crf:20}})
const opts=buildGdiGrabArgs({{x:0,y:0,width:1280,height:720}},opt,'output.mp4')
console.log(JSON.stringify(opts.slice(opts.indexOf('-an'),-1)))
"""
    legacy = json.loads(
        subprocess.check_output(["node", "--input-type=module", "-e", code])
    )
    source = (PROJECT / "plugins/screen-recorder/service/encode.rs").read_text(
        encoding="utf-8"
    )
    body = (
        source.split("pub(super) fn video(", 1)[1]
        .split("c.args([", 1)[1]
        .split("])", 1)[0]
    )
    newer = re.findall(r'"([^"]+)"', body)
    for flags in [legacy, newer]:
        assert flags[0] == "-an" and flags[flags.index("-crf") + 1] == "20"
        assert not {"-i", "-f", "desktop", "gdigrab"}.intersection(flags)
        assert "libx264" in flags and "ultrafast" in flags and "yuv420p" in flags
    return [legacy, newer]


def measure(exe, flags, path):
    start = time.perf_counter()
    args = [
        exe,
        "-nostdin",
        "-loglevel",
        "error",
        "-y",
        *(["-re"] if "--realtime" in sys.argv else []),
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=1280x720:r=24:d=5,format=bgra",
        *flags,
        path,
    ]
    with subprocess.Popen(args, creationflags=subprocess.CREATE_NO_WINDOW) as pr:
        assert pr.wait(60) == 0
        elapsed = (time.perf_counter() - start) * 1000
        kernel = c.WinDLL("kernel32", use_last_error=True)
        proc = c.c_void_p(int(pr._handle))
        samples = [c.c_uint64() for _ in range(4)]
        assert kernel.GetProcessTimes(proc, *(c.byref(x) for x in samples))
        buf = (c.c_size_t * 11)()
        buf[0] = c.sizeof(buf)
        assert kernel.K32GetProcessMemoryInfo(proc, c.byref(buf), c.sizeof(buf))
        cpu = (samples[2].value + samples[3].value) / 10000
    assert path.stat().st_size > 10000
    return {
        "wall_ms": round(elapsed, 2),
        "cpu_ms": round(cpu, 2),
        "peak_ws_mib": round(buf[1] / 1048576, 2),
        "output_bytes": path.stat().st_size,
    }


def main(exe):
    flags = output_args()
    print(
        "MP4 encoder-only comparison, 120 synthetic BGRA frames at 720p, 24 fps",
        flush=True,
    )
    rounds = [[], []]
    with tempfile.TemporaryDirectory(prefix="dj-media-") as directory:
        for r in range(6):
            for ver in (0, 1) if r % 2 == 0 else (1, 0):
                path = Path(directory) / f"v{ver}.mp4"
                sample = measure(exe, flags[ver], path)
                if r:
                    rounds[ver].append(sample)
        for ver in range(2):
            path = Path(directory) / f"v{ver}.mp4"
            read = subprocess.check_output(
                [
                    exe,
                    "-nostdin",
                    "-loglevel",
                    "error",
                    "-i",
                    path,
                    "-progress",
                    "pipe:1",
                    "-f",
                    "null",
                    "-",
                ],
                text=True,
            )
            assert int(re.findall("^frame=(.+)$", read, re.MULTILINE)[-1]) == 120
            med = {
                key: statistics.median(x[key] for x in rounds[ver])
                for key in rounds[ver][0]
            }
            print(
                f"{ver + 1}.x",
                json.dumps({"flags": flags[ver], "rounds": rounds[ver], "median": med}),
            )


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve(strict=True))
