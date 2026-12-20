"""Install an intentionally non-registering test client in a disposable profile."""

import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from run import demo, expect, u, wait, waitproc
from tabs import children, control, ping, shot, showing, title


def exercise(start, job, root, profile, win, core, samples):
    main = win()
    client = start("--install", str(samples))
    assert waitproc(client.hp, 30000) == 0
    apps = json.loads((root / "native-v1/apps.json").read_bytes())
    assert "test-timeout" in apps
    row = sorted(apps, key=lambda s: apps[s]["current"]["order"]).index("test-timeout")

    def op(n):
        expect(u.PostMessageW(main, 0x111, n, 0))

    def visible(n):
        return control(main, n) and showing(control(main, n))

    def pending():
        begin = time.perf_counter()
        op(1001 + 10 * row)
        wait(lambda: visible(300), "immediate pending tab", 3)
        assert "测试等待" in title(control(main, 300))
        time.sleep(0.45)
        assert not visible(19) and not visible(20)
        shot(main, "pending")
        wait(lambda: visible(19), "cancel after three seconds", 7)
        elapsed = time.perf_counter() - begin
        assert 2.9 < elapsed < 8 and not children(main)
        ping(main)
        print(f"pending tab, phase and cancel at {elapsed:.2f}s PASS", flush=True)
        shot(main, "slow")
        return begin

    op(10)
    ping(main)
    time.sleep(0.3)
    pending()
    op(19)
    wait(lambda: not visible(300), "cancel startup")
    begin = pending()
    wait(lambda: visible(20) and visible(21), "timeout and retry", 43)
    elapsed = time.perf_counter() - begin
    assert 34.8 < elapsed < 45
    print(f"timeout at {elapsed:.2f}s PASS", flush=True)
    shot(main, "timeout")
    op(20)
    wait(lambda: not visible(20) and not visible(19), "retry did not reset")
    wait(lambda: visible(19), "retry did not reach long phase", 7)
    assert not visible(302)
    op(19)
    wait(lambda: not visible(300), "cancel retry")
    print("retry starts new phase, cancel, no duplicate PASS", flush=True)


if __name__ == "__main__":
    project = Path(__file__).resolve().parents[2]
    core = Path(sys.argv[1]).resolve(strict=True)
    Path(sys.argv[3]).mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=project / "build") as tmp:
        temp = Path(tmp)
        path = temp / "app.json"
        path.write_text(
            json.dumps(
                {
                    "id": "test-timeout",
                    "version": "1.0.0",
                    "api": 2,
                    "title": "测试等待",
                    "order": 99,
                    "background": False,
                    "summary": "Test-only client without a view",
                    "runtime": {"api": 2, "min": "2.2.0"},
                }
            ),
            encoding="utf8",
        )
        stub = temp / "stub.rs"
        stub.write_text(
            '#![windows_subsystem = "windows"]\nfn main() {}', encoding="ascii"
        )
        exe = temp / "app.exe"
        package = temp / "test-timeout.djn"
        subprocess.run(["rustc", str(stub), "-o", str(exe)], check=True)
        subprocess.run(
            [
                str(project / "target/host/release/dj-pack.exe"),
                str(project / "build/local.key"),
                str(path),
                str(exe),
                str(package),
            ],
            check=True,
        )
        demo(core, [], package, exercise, ("--center",))
