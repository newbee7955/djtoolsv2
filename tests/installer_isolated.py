"""Test a signed ZIP with unique Inno identities when the real app is installed.

Only the test installer metadata changes. All payload bytes come from the supplied
ZIPs. Do not distribute either temporary installer.

Requires Inno Setup 6.4+ (`ISCC.exe` on PATH or via `--iscc`). Pass `--check-handover`
to additionally document/verify the `--apply-setup <setup> <sha256> <app_dir>` handover
command using a random non-default `--profile` after building the isolated Setup EXE.
"""

import argparse
import ctypes
from importlib import import_module
import os
import re
import secrets
import shutil
import subprocess
import sys
import time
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
    check_handover=False,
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
            SOURCE / "tools/installer/brand.py",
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
            if check_handover:
                _check_setup_handover(root, new, old, current, identity, name)
        assert installer.registration() == original


def _check_setup_handover(root, new_setup, old_setup, archive, identity, name):
    """Exercise handover/dj-core.exe --apply-setup with a random non-default profile.

    Only invoked when explicitly requested with `--check-handover` (requires ISCC).
    """
    profile = "handover-" + secrets.token_hex(4)
    app = root / "qa-handover" / "Doujiao2"
    handover_dir = (
        root
        / "Local"
        / "Doujiao2"
        / "profiles"
        / profile
        / "native-v1"
        / "host-update"
        / "handover"
    )
    handover_dir.mkdir(parents=True, exist_ok=True)
    env = dict(
        os.environ,
        LOCALAPPDATA=str(root / "Local"),
        APPDATA=str(root / "Roaming"),
        TMP=str(root),
        TEMP=str(root),
    )
    for k in ("LOCALAPPDATA", "APPDATA"):
        Path(env[k]).mkdir(parents=True, exist_ok=True)
    installer_exe = old_setup or new_setup
    # Note: testing a distinct old -> new version handover requires --previous.
    subprocess.run(
        [installer_exe, *installer.SILENT, "/DIR=" + str(app)],
        cwd=root,
        env=env,
        creationflags=subprocess.CREATE_NO_WINDOW,
        timeout=240,
        check=True,
    )
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    window_class = f"Doujiao2.Manager.{profile}"
    try:
        handover_exe = handover_dir / "dj-core.exe"
        # Use the installed host when it supports --apply-setup; when upgrading
        # from a legacy pre-2.0.5 Setup (e.g. 2.0.4), extract the new host binary
        # into handover/ so we still verify the full silent upgrade + restart flow.
        installed_core = (app / "dj-core.exe").read_bytes()
        if b"--apply-setup" in installed_core:
            shutil.copyfile(app / "dj-core.exe", handover_exe)
        else:
            from zipfile import ZipFile

            with ZipFile(archive) as z:
                member = next(n for n in z.namelist() if n.endswith("/dj-core.exe"))
                handover_exe.write_bytes(z.read(member))
        new_sha = installer.sha(new_setup)
        # Verify the real --apply-setup handover path invokes /SILENT /SP- /NORESTART
        # and restarts dj-core.exe with the original non-default --profile.
        subprocess.run(
            [
                handover_exe,
                "--batch",
                "--profile",
                profile,
                "--apply-setup",
                new_setup,
                new_sha,
                app,
            ],
            cwd=handover_dir,
            env=env,
            creationflags=subprocess.CREATE_NO_WINDOW,
            timeout=240,
            check=True,
        )
        deadline = time.monotonic() + 60
        hwnd = 0
        while not hwnd and time.monotonic() < deadline:
            hwnd = user32.FindWindowW(window_class, None)
            if not hwnd:
                time.sleep(0.1)
        installer.check(
            bool(hwnd),
            f"restarted manager with preserved profile ({profile}) did not appear",
        )
        installer.matches_archive(app, archive)
        print(
            f"Setup handover (--apply-setup, --profile {profile}, {name}/{identity}) PASS",
            flush=True,
        )
    finally:
        exit_deadline = time.monotonic() + 20
        while time.monotonic() < exit_deadline:
            hwnd = user32.FindWindowW(window_class, None)
            if not hwnd:
                break
            user32.PostMessageW(hwnd, 0x0111, 8, 0)
            time.sleep(0.2)
        installer.check(
            not user32.FindWindowW(window_class, None),
            f"restarted manager ({profile}) did not exit cleanly before uninstall",
        )
        info = installer.registration()
        if info and Path(info["InstallLocation"]) == app:
            unins = Path(info["UninstallString"].strip('"'))
            subprocess.run(
                [unins, *installer.SILENT],
                cwd=root,
                env=env,
                creationflags=subprocess.CREATE_NO_WINDOW,
                timeout=240,
                check=False,
            )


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
    parser.add_argument(
        "--check-handover",
        action="store_true",
        help="Also verify --apply-setup handover with a random non-default --profile (requires ISCC; supply --previous for distinct old->new version handover)",
    )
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
        args.check_handover,
    )
