"""Run Preview and stable packages on the current host, then upgrade each in a disposable profile."""

import hashlib
import json
import os
import secrets
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


def snapshot(base):
    return {
        p.relative_to(base): hashlib.sha256(p.read_bytes()).hexdigest()
        for p in base.rglob("*")
        if p.is_file()
    }


def test(previous, current):
    old = previous.parent / "plugins"
    bundled = current.parent / "plugins"
    previous_packages = sorted(old.glob("*.djn"))
    assert len(previous_packages) in (8, 12, 16)
    legacy = all(p.name.endswith("-2.4.0.djn") for p in previous_packages)
    expected = {
        p.stem.rsplit("-", 1)[0]: p.stem.rsplit("-", 1)[1]
        for p in bundled.glob("*.djn")
    }
    media = len(expected) == 16
    patched = (
        {"settings", "remote-assist", "screen-recorder", "samba-manager"}
        if "2.8.2" in expected.values()
        else set()
    )
    upgrades = (
        {"remote-assist", "object-storage", "screen-recorder", "video-analyzer"}
        if media
        else set()
    )
    assert len(expected) == 12 + len(upgrades)
    revised = (
        {
            "samba-manager",
            "markdown-editor",
            "remote-assist",
            "clipboard-history",
            "video-downloader",
            "knowledge-base",
            "object-storage",
            "file-workspace",
        }
        if "2.9.2" in expected.values()
        else set()
    )
    refreshed = (
        {"time-album", "samba-manager"} if "2.9.1" in expected.values() else set()
    )
    album = expected.get("time-album") == "2.9.3"
    release_204 = {
        "knowledge-base": "2.11.4",
        "remote-assist": "2.10.4",
        "samba-manager": "2.10.4",
        "settings": "2.10.3",
        "time-album": "2.10.3",
        "video-downloader": "2.10.2",
    }
    assert all(
        (
            v == release_204.get(k, "2.10.1")
            if expected.get("knowledge-base") == "2.11.4"
            else v in {"2.10.1", "2.11.0", "2.11.1", "2.11.2", "2.11.3"}
            if k == "knowledge-base" and expected.get("settings") == "2.10.3"
            else v in {"2.10.1", "2.10.2", "2.10.3"}
            if k == "remote-assist" and expected.get("settings") == "2.10.3"
            else v in {"2.10.1", "2.10.2"}
            if k == "time-album" and expected.get("settings") == "2.10.3"
            else v == ("2.10.3" if k in {"settings", "samba-manager"} else "2.10.1")
            if expected.get("settings") == "2.10.3"
            else v == ("2.10.2" if k == "settings" else "2.10.1")
            if expected.get("settings") == "2.10.2"
            else v == "2.10.1"
            if "2.10.1" in expected.values()
            else v == "2.10.0"
            if "2.10.0" in expected.values()
            else v == "2.9.3"
            if album and k == "time-album"
            else v == "2.9.2"
            if k in revised
            else v == "2.9.1"
            if k in refreshed
            else v == "2.9.0"
            if "2.9.0" in expected.values()
            else v == "2.8.2"
            if k in patched
            else v == "2.8.0"
            if media and k in upgrades | {"samba-manager", "time-album", "settings"}
            else v == "2.7.0" or (k, v) == ("image-editor", "2.7.2")
        )
        for k, v in expected.items()
    )
    new_ids = {
        "clipboard-history",
        "lan-transfer",
        "image-editor",
        "drop-shelf",
    } | upgrades
    baseline = [snapshot(p.parent) for p in (previous, current)]
    with tempfile.TemporaryDirectory(prefix="djcompat-") as name:
        local = Path(name)
        (local / "roaming").mkdir()
        profile = "compat-" + secrets.token_hex(5)
        base = local / "Doujiao2/profiles" / profile / "native-v1"
        env = dict(os.environ, APPDATA=str(local / "roaming"), LOCALAPPDATA=name)

        def call(*args):
            result = subprocess.run(
                [current, "--batch", "--profile", profile, *args],
                cwd=current.parent,
                env=env,
                timeout=110,
                check=False,
                capture_output=True,
            )
            assert result.returncode == 0, (args, result.stderr)

        def versions():
            return {
                key: entry["current"]["version"]
                for key, entry in json.loads((base / "apps.json").read_bytes()).items()
            }

        for package in previous_packages:
            call("--install", package)
        original = versions()
        assert len(original) == len(previous_packages) and set(original.values()) <= {
            "2.4.0",
            "2.5.0",
            "2.5.2",
            "2.6.0",
            "2.7.0",
            "2.7.2",
            "2.8.0",
            "2.8.2",
            "2.9.0",
            "2.9.1",
            "2.9.2",
            "2.9.3",
            "2.10.0",
            "2.10.1",
            "2.10.2",
            "2.10.3",
            "2.11.0",
            "2.11.1",
            "2.11.2",
            "2.11.3",
        }
        call("--verify")
        for name in sorted(original):
            current_version = expected[name]
            if original[name] == current_version:
                assert (old / f"{name}-{current_version}.djn").read_bytes() == (
                    bundled / f"{name}-{current_version}.djn"
                ).read_bytes()
                continue
            call("--upgrade", bundled / f"{name}-{current_version}.djn")
            assert versions() == {**original, name: current_version}
            call("--check-ui", name)
            call("--rollback", name)
            assert versions() == original
            call("--check-ui", name)
            print(
                name,
                original[name],
                f"-> {current_version} -> rollback, other plugins unchanged PASS",
                flush=True,
            )
        call("--verify")
        call("--init")
        assert versions() == {
            **original,
            **{k: expected[k] for k in new_ids - set(original)},
        }, "a deliberate rollback must survive a restart"
        print(
            "Remaining bytes before second fixture",
            shutil.disk_usage(local).free,
            flush=True,
        )
        # Exercise the real upgrade path with a disabled and an uninstalled optional app.
        profile = "upgrade-" + secrets.token_hex(5)
        base = local / "Doujiao2/profiles" / profile / "native-v1"
        for arguments in (
            ("--init",),
            *([("--disable", "settings")] if legacy else []),
            ("--disable", "samba-manager"),
            ("--uninstall", "markdown-editor"),
        ):
            prior_test = subprocess.run(
                [previous, "--batch", "--profile", profile, *arguments],
                cwd=previous.parent,
                env=env,
                check=False,
                timeout=90,
                capture_output=True,
            )
            assert prior_test.returncode == 0, (
                arguments,
                prior_test.stderr,
                shutil.disk_usage(local).free,
            )
        call("--init")
        active = json.loads((base / "apps.json").read_bytes())
        assert (
            "markdown-editor" not in active and not active["samba-manager"]["enabled"]
        )
        assert active["settings"]["enabled"] and versions() == {
            k: expected[k] for k in active
        }
        call("--verify")
        assert len(active) == len(expected) - 1 and new_ids.issubset(active)
        if media:
            call("--uninstall", "screen-recorder")
            call("--disable", "remote-assist")
        call("--uninstall", "drop-shelf")
        call("--disable", "clipboard-history")
        rolled_back = (
            "knowledge-base"
            if (original.get("knowledge-base"), expected.get("knowledge-base"))
            in {
                ("2.10.1", "2.11.0"),
                ("2.10.1", "2.11.1"),
                ("2.10.1", "2.11.2"),
                ("2.11.0", "2.11.1"),
                ("2.11.0", "2.11.2"),
                ("2.11.1", "2.11.2"),
                ("2.10.1", "2.11.3"),
                ("2.11.0", "2.11.3"),
                ("2.11.1", "2.11.3"),
                ("2.11.2", "2.11.3"),
                ("2.10.1", "2.11.4"),
                ("2.11.0", "2.11.4"),
                ("2.11.1", "2.11.4"),
                ("2.11.2", "2.11.4"),
                ("2.11.3", "2.11.4"),
            }
            else "samba-manager"
            if original.get("samba-manager") == "2.10.1"
            and expected.get("samba-manager") == "2.10.3"
            else "time-album"
            if album
            else "video-downloader"
            if revised
            else "time-album"
            if original.get("time-album") == "2.9.0" and refreshed
            else "remote-assist"
            if len(original) == 16
            else "image-editor"
            if original["time-album"] == expected["time-album"]
            else "time-album"
        )
        call("--rollback", rolled_back)
        call("--init")
        active = json.loads((base / "apps.json").read_bytes())
        assert "drop-shelf" not in active and "markdown-editor" not in active
        assert (
            not active["clipboard-history"]["enabled"]
            and not active["samba-manager"]["enabled"]
        )
        if media:
            assert (
                "screen-recorder" not in active
                and not active["remote-assist"]["enabled"]
            )
        assert versions()[rolled_back] == original[rolled_back]
        call("--verify")
        print(
            f"Optional states preserved, new plugins added just once, {rolled_back} rollback PASS"
        )
        assert baseline == [snapshot(p.parent) for p in (previous, current)]
        assert len(list(base.parent.parent.iterdir())) == 2


if __name__ == "__main__":
    test(Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]).resolve(strict=True))
