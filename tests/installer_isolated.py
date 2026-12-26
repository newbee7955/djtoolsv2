"""Test a signed ZIP with unique Inno identities when the real app is installed.

Only the test installer metadata changes. All payload bytes come from the supplied
ZIPs. Do not distribute either temporary installer.
"""

import argparse
from importlib import import_module
import re
import secrets
import shutil
import subprocess
import sys
from pathlib import Path
from unittest.mock import patch

import installer

SOURCE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SOURCE / "tools/installer"))
setup = import_module("build")


def exercise(
    current,
    digest,
    iscc,
    previous=None,
    prior_digest=None,
    screens=None,
    switch=None,
    switch_hash=None,
):
    compiler = setup.compiler(iscc)
    nonce = secrets.token_hex(8)
    identity = "Doujiao2.Test." + nonce
    name = "豆角 QA " + nonce
    original = installer.registration()
    # Inno releases its temporary uninstaller asynchronously. Retry transient
    # sharing violations, but still fail if the test tree cannot be removed.
    with installer.JobDirectory(prefix="dj-installer-qa-") as scratch:
        root = Path(scratch).resolve()
        tools = root / "tools/installer"
        tools.mkdir(parents=True)
        for source in [
            SOURCE / "native/resources/doujiao.ico",
            SOURCE / "tools/installer/zh-CN.isl",
            *(SOURCE / "plugins").glob("*/app.json"),
        ]:
            dest = root / source.relative_to(SOURCE)
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, dest)
        script = (SOURCE / "tools/installer/setup.iss").read_text("utf-8-sig")
        assert "AppId=Doujiao2.Desktop\n" in script and "{#ProductName}" in script
        script = script.replace("Doujiao2.Desktop", identity)
        script = script.replace("{#ProductName}", name)
        script = script.replace(
            r"DefaultDirName={localappdata}\Programs\Doujiao2",
            "DefaultDirName=" + str(root / "qa-app"),
        )
        (tools / "setup.iss").write_text(script, encoding="utf-8-sig")

        def compile_zip(archive, trusted, version):
            (root / "release-version.txt").write_text(version, encoding="ascii")
            setup.build(archive, trusted, compiler, root)
            return root / (archive.stem + "-Setup.exe")

        with patch.object(setup, "ROOT", root), patch.object(setup, "HERE", tools):
            old = None
            if previous:
                if not prior_digest or setup.digest(previous) != prior_digest.lower():
                    raise ValueError("Supply the previous release digest")
                copy = root / previous.name
                shutil.copyfile(previous, copy)
                stable = re.fullmatch(
                    r"Doujiao2-(2\.\d+\.\d+)(?:-Online)?-win-x64", copy.stem
                )
                prior_version = stable[1] if stable else "2.0.0-preview.14"
                old = compile_zip(copy, prior_digest, prior_version)
            version = (SOURCE / "release-version.txt").read_text("ascii")
            new = compile_zip(current, digest, version)
            alternate = None
            if switch:
                if not switch_hash or ("-Online-" in current.name) == (
                    "-Online-" in switch.name
                ):
                    raise ValueError(
                        "Supply the opposite edition and its trusted ZIP SHA-256"
                    )
                src = switch.resolve(strict=True)
                alternate = (compile_zip(src, switch_hash, version), src)

        if screens:
            subprocess.run(
                [
                    sys.executable,
                    "-X",
                    "utf8",
                    "-B",
                    SOURCE / "tests/perf/installer_ui.py",
                    new,
                    screens,
                ],
                check=True,
                timeout=90,
            )
        key = installer.APP_KEY.replace("Doujiao2.Desktop", identity)
        assert identity in key
        with patch.object(installer, "APP_KEY", key):
            installer.exercise(root, new, old, current, name + ".lnk", alternate)
        assert installer.registration() == original


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--iscc", type=Path)
    parser.add_argument(
        "--screens", type=Path, help="Also test the wizard on a private desktop"
    )
    parser.add_argument("--previous", "--previous-r4", type=Path)
    parser.add_argument("--previous-sha256")
    parser.add_argument("--switch-zip", type=Path)
    parser.add_argument("--switch-sha256")
    args = parser.parse_args()
    exercise(
        args.archive.resolve(strict=True),
        args.sha256,
        args.iscc,
        args.previous,
        args.previous_sha256,
        args.screens,
        args.switch_zip,
        args.switch_sha256,
    )
