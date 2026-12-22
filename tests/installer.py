"""Exercise the actual Inno packages in a throwaway folder, never an existing install."""

import argparse
import base64
import ctypes
import hashlib
import json
import os
import secrets
import subprocess
import time
import winreg
from pathlib import Path
from zipfile import ZipFile

from perf.run import JobDirectory

APP_KEY = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Doujiao2.Desktop_is1"
SILENT = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"]


def check(condition, text):
    if not condition:
        raise RuntimeError(text)


def directory(csidl):
    result = ctypes.create_unicode_buffer(1024)
    check(
        ctypes.windll.shell32.SHGetFolderPathW(None, csidl, None, 0, result) == 0,
        "Known folder",
    )
    return Path(result.value)


def registration():
    try:
        key = winreg.OpenKey(
            winreg.HKEY_CURRENT_USER,
            APP_KEY,
            0,
            winreg.KEY_READ | winreg.KEY_WOW64_64KEY,
        )
    except FileNotFoundError:
        return None
    with key:
        return {
            k: winreg.QueryValueEx(key, k)[0]
            for k in (
                "InstallLocation",
                "UninstallString",
                "DisplayVersion",
                "DisplayName",
            )
        }


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def matches_archive(folder, archive):
    with ZipFile(archive) as z:
        wanted = set()
        for item in z.infolist():
            name = item.filename.split("/", 1)[1]
            wanted.add(name)
            with z.open(item) as f:
                check(
                    sha(folder / name) == hashlib.file_digest(f, "sha256").hexdigest(),
                    name,
                )
        actual = {
            p.relative_to(folder).as_posix()
            for p in folder.rglob("*")
            if p.is_file()
            and p.parent != folder / "uninstall"
            and p.name != "keep-test.txt"
        }
        check(actual == wanted, f"Unexpected files {actual ^ wanted}")
        print(f"{len(wanted)} installed files match {archive.name}", flush=True)


def check_link(link, target):
    check(link.is_file(), "Expected shortcut " + str(link))
    cmd = (
        "$ErrorActionPreference='Stop'; $w=New-Object -ComObject WScript.Shell; "
        "$s=$w.CreateShortcut($env:DJ_TEST_LINK); if($s.Arguments) {exit 2}; "
        "[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($s.TargetPath))"
    )
    output = subprocess.check_output(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", cmd],
        env=dict(os.environ, DJ_TEST_LINK=str(link)),
        creationflags=subprocess.CREATE_NO_WINDOW,
        timeout=20,
    )
    actual = Path(base64.b64decode(output).decode("utf8"))
    check(actual.samefile(target), f"Shortcut target mismatch: {actual} vs {target}")


def exercise(root, installer, previous, archive, link_name, switch=None):
    env = dict(
        os.environ,
        LOCALAPPDATA=str(root / "Local"),
        APPDATA=str(root / "Roaming"),
        TMP=str(root),
        TEMP=str(root),
    )
    for k in ("LOCALAPPDATA", "APPDATA"):
        Path(env[k]).mkdir()
    profile = "setup-" + secrets.token_hex(5)
    app = root / "安装 测试" / "Doujiao2"
    core = app / "dj-core.exe"
    profile_dir = root / "Local" / "Doujiao2" / "profiles" / profile
    profile_dir.mkdir(parents=True)
    canary = profile_dir / "data.txt"
    canary.write_bytes(b"retain user data")
    programs, desktop = [directory(n) / link_name for n in (2, 16)]
    check(
        not registration() and not programs.exists() and not desktop.exists(),
        "Existing 2.x installer or shortcut. Run in a clean test account.",
    )

    def setup(path, *extra, reject=False):
        log = root / ("setup-" + secrets.token_hex(4) + ".log")
        proc = subprocess.run(
            [path, *SILENT, "/LOG=" + str(log), *extra],
            cwd=root,
            env=env,
            creationflags=subprocess.CREATE_NO_WINDOW,
            timeout=240,
            check=False,
        )
        if (proc.returncode == 0) == reject:
            if log.exists():
                print(log.read_text("utf-8-sig", errors="replace")[-1150:])
            raise RuntimeError(
                f"Unexpected Setup status for {path.name}: {proc.returncode}"
            )
        return proc.returncode

    def owned():
        info = registration()
        check(
            info and Path(info["InstallLocation"]) == app,
            "Unexpected installation owner",
        )
        return info

    def uninstall():
        path = Path(owned()["UninstallString"].strip('"'))
        check(
            path.parent == app / "uninstall" and path.name == "unins000.exe",
            "Wrong uninstaller",
        )
        setup(path)
        for _ in range(100):
            if (
                not registration()
                and not path.exists()
                and not list(root.glob("iu-*.tmp"))
            ):
                break
            time.sleep(0.1)
        check(
            not registration()
            and not core.exists()
            and not programs.exists()
            and not desktop.exists(),
            "Program registration, files or shortcuts remain",
        )

    def host(command):
        return subprocess.run(
            [core, "--profile", profile, command, "--batch"],
            cwd=app,
            env=env,
            capture_output=True,
            creationflags=subprocess.CREATE_NO_WINDOW,
            timeout=150,
            check=True,
        ).stdout

    try:
        occupied = root / "免安装目录"
        occupied.mkdir()
        existing = occupied / "dj-core.exe"
        existing.write_bytes(b"leave this other copy alone")
        setup(installer, "/DIR=" + str(occupied), reject=True)
        check(
            existing.read_bytes() == b"leave this other copy alone"
            and not registration(),
            "Overwrote an unrelated directory",
        )
        print("Non-empty directory rejected", flush=True)
        setup(previous or installer, "/DIR=" + str(app), "/TASKS=desktopicon")
        print(owned()["DisplayName"], flush=True)
        check_link(programs, core)
        check_link(desktop, core)
        if previous:
            archive3 = previous.with_name(previous.name.replace("-Setup.exe", ".zip"))
            matches_archive(app, archive3)
        host("--init")
        host("--verify")
        marker = app / "keep-test.txt"
        marker.write_bytes(b"unowned")
        with core.open("rb") as held:
            # Hold an actual deny-write handle, even when Python's ordinary file
            # objects on Windows permit shared writes.
            import _winapi

            handle = _winapi.CreateFile(str(core), 0x80000000, 1, 0, 3, 0, 0)
            try:
                setup(installer, "/DIR=" + str(app), reject=True)
                setup(Path(owned()["UninstallString"].strip('"')), reject=True)
            finally:
                _winapi.CloseHandle(handle)
            check(held.read(2) == b"MZ", "Locked program changed")
        print("Protected occupied executable on upgrade and uninstall", flush=True)
        setup(installer)
        print(owned()["DisplayName"], flush=True)
        matches_archive(app, archive)
        host("--self-test")
        host("--init")
        host("--verify")
        index = json.loads((profile_dir / "native-v1/apps.json").read_bytes())
        packages = {p.name for p in (app / "plugins").glob("*.djn")}
        installed = {
            f"{key}-{slot['current']['version']}.djn" for key, slot in index.items()
        }
        if "-Online-win-x64" in archive.stem:
            check(not packages, "Unexpected plugin in online installation")
            if not previous:
                check(not index, "Online --init installed a plugin")
            print("Verified online host, zero bundled plugins", flush=True)
        else:
            check(
                len(index) == 16 and installed == packages,
                "Unexpected installed plugin index",
            )
            print(
                "Verified installed host and all 16 bundled plugin versions", flush=True
            )
        if previous:
            setup(previous, reject=True)
            print("Downgrade refused", flush=True)
        (app / "README.md").write_bytes(b"repair this file")
        setup(installer)
        matches_archive(app, archive)
        check_link(programs, core)
        check_link(desktop, core)
        print("Repair and shortcut targets OK", flush=True)
        if switch:
            other_setup, other_zip = switch
            for exe, source in [(other_setup, other_zip), (installer, archive)]:
                setup(exe)
                matches_archive(app, source)
                host("--self-test")
                host("--init")
                host("--verify")
                now = json.loads((profile_dir / "native-v1/apps.json").read_bytes())
                check(
                    set(now) == set(index) | {"settings"},
                    "Edition switch changed plugin choices",
                )
                check(
                    canary.read_bytes() == b"retain user data", "Profile lost on switch"
                )
            print(
                "Both edition switches preserved choices and retired old payloads",
                flush=True,
            )
        uninstall()
        check(
            marker.read_bytes() == b"unowned"
            and canary.read_bytes() == b"retain user data"
            and (profile_dir / "native-v1/apps.json").exists(),
            "Unowned data lost",
        )
        print(
            "PASS uninstall removed both links, program and registration, preserved profile and unrelated files"
        )
    finally:
        if registration():
            uninstall()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("installer", type=Path)
    parser.add_argument("--previous", type=Path)
    opts = parser.parse_args()
    current = opts.installer.resolve(strict=True)
    old = opts.previous.resolve(strict=True) if opts.previous else None
    for file in filter(None, (current, old)):
        check(
            file.with_suffix(".exe.sha256").read_text("ascii").strip()
            == f"{sha(file)}  {file.name}",
            "Check Setup digest first",
        )
    full = current.with_name(current.name.replace("-Setup.exe", ".zip"))
    with JobDirectory(prefix="doujiao2-installer-test-") as scratch:
        exercise(Path(scratch).resolve(), current, old, full, "豆角 2.0.lnk")
