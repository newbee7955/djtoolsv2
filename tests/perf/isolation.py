"""Run from a freshly extracted 2.x distribution using disposable application data."""

import hashlib
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path


def snapshot(paths):
    return {
        p: (p.stat().st_mtime_ns, hashlib.sha256(p.read_bytes()).digest())
        for path in paths
        for p in path.rglob("*")
        if p.is_file()
    }


def main():
    core = Path(sys.argv[1]).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="dj-isolated-") as folder:
        root = Path(folder)
        local = root / "AppData/Local"
        roaming = root / "AppData/Roaming"
        profiles = local / "Doujiao2/profiles"
        old = [
            roaming / "doujiao",
            roaming / "豆角",
            local / "DJTOOLS",
            profiles / "phase2",
            profiles / "plugins5",
            profiles / "shared6",
            profiles / "workspace7",
            profiles / "shared8",
        ]
        for path in old:
            (path / ".kb").mkdir(parents=True)
            (path / ".kb/kb.json").write_bytes(b'{"id":"legacy-test-only"}')
            (path / "preferences.dat").write_bytes(os.urandom(24))
        before = snapshot(old)
        env = dict(os.environ, APPDATA=str(roaming), LOCALAPPDATA=str(local))

        def check(*args, accepted=True):
            run = subprocess.run(
                [core, "--batch", *args],
                cwd=core.parent,
                env=env,
                check=False,
                capture_output=True,
                timeout=100,
            )
            assert (run.returncode == 0) == accepted, (args, run.returncode, run.stderr)

        for old_id in (
            "phase2",
            "plugins5",
            "shared6",
            "workspace7",
            "shared8",
            "../stable9",
            "a/b",
        ):
            check("--profile", old_id, "--init", accepted=False)
        check("--init")
        check("--verify")
        index = profiles / "stable9/native-v1/apps.json"
        installed = json.loads(index.read_bytes())
        assert len(installed) == 16
        expected = {p.name for p in (core.parent / "plugins").glob("*.djn")}
        assert {
            f"{app}-{slot['current']['version']}.djn" for app, slot in installed.items()
        } == expected
        for app in installed:
            print("Checking", app, flush=True)
            check("--check-app", app)
            check("--check-ui", app)
        assert before == snapshot(old)
        assert {p.name for p in profiles.iterdir()} == {
            "stable9",
            "plugins5",
            "phase2",
            "shared6",
            "workspace7",
            "shared8",
        }
        print(
            "Default stable9, 16 packages, 16 UI checks, blocked old profiles, unchanged fixtures PASS"
        )


if __name__ == "__main__":
    main()
