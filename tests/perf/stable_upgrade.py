"""Run an upgrade and a rollback with synthetic profiles, outside every user instance."""

import json
import os
import secrets
import subprocess
import sys
import tempfile
from pathlib import Path


def exercise(old, current):
    assert old.name == current.name == "dj-core.exe" and old != current
    with tempfile.TemporaryDirectory(prefix="dj-stable-upgrade-") as scratch:
        root = Path(scratch)
        profile = "upgrade-" + secrets.token_hex(6)
        env = dict(os.environ, LOCALAPPDATA=scratch, APPDATA=str(root / "roaming"))
        data = root / "Doujiao2" / "profiles" / profile
        index = data / "native-v1" / "apps.json"

        def run(exe, *action, reject=False):
            result = subprocess.run(
                [exe, "--profile", profile, "--batch", *action],
                env=env,
                cwd=exe.parent,
                capture_output=True,
                timeout=160,
                check=False,
                creationflags=subprocess.CREATE_NO_WINDOW,
            )
            assert (result.returncode == 0) != reject, (action, result.stderr)
            return json.loads(index.read_bytes())

        original = run(old, "--init")
        assert len(original) == 16
        run(old, "--disable", "dev-toys")
        before = run(old, "--uninstall", "drop-shelf")
        assert set(before) == set(original) - {"drop-shelf"}
        assert not before["dev-toys"]["enabled"]
        canary = data / "documents" / "keep.md"
        canary.parent.mkdir(exist_ok=True)
        canary.write_bytes(b"keep this draft")
        now = run(current, "--init")
        assert set(now) == set(before)
        for app, slot in now.items():
            if slot["current"] == before[app]["current"]:
                assert slot == before[app], app
            else:
                assert slot["previous"] == before[app]["current"], app
            name = f"{app}-{slot['current']['version']}.djn"
            assert (current.parent / "plugins" / name).is_file(), app
            assert slot["enabled"] == (app != "dev-toys"), app
        run(current, "--verify")
        run(current, "--disable", "settings", reject=True)
        run(current, "--uninstall", "settings", reject=True)
        run(current, "--enable", "dev-toys")
        target = next(
            app
            for app in ("object-storage", "knowledge-base")
            if now[app]["current"] != before[app]["current"]
        )
        run(current, "--rollback", target)
        restored = run(current, "--init")
        assert restored[target]["current"] == before[target]["current"]
        assert restored["settings"]["current"] == now["settings"]["current"]
        assert (
            "drop-shelf" not in restored and canary.read_bytes() == b"keep this draft"
        )
        run(current, "--verify")
        print("Upgrade, disable, uninstall, rollback, system protection and draft PASS")


if __name__ == "__main__":
    exercise(
        Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]).resolve(strict=True)
    )
