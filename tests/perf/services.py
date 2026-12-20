"""Exercise the real signed background process without touching users' profiles."""

import ctypes as c
import json
import os
import subprocess
import sys
from pathlib import Path

from run import DWORD, B, H, P, demo, expect, find, fn, k, wait, waitproc
from tabs import children, pid, ping, showing


def exercise(start, job, root, profile, win, core, samples):
    index = json.loads((root / "native-v1/apps.json").read_bytes())

    def actor(name):
        return find(f"Doujiao2.Native.{profile}.{name}", None)

    def run(*args, ok=True):
        process = start(*args)
        assert waitproc(process.hp, 60000) == 0, args
        status = DWORD()
        expect(fn(k, "GetExitCodeProcess", B, H, P)(process.hp, c.byref(status)))
        assert (status.value == 0) == ok, (args, status.value)

    def connect():
        version = index["settings"]["current"]["version"]
        exe = root / "native-v1/apps/settings" / version / "app.exe"
        env = dict(
            os.environ,
            DOUJIAO_PROFILE=profile,
            DOUJIAO_ID="settings",
            DOUJIAO_HOST=str(core),
        )
        subprocess.run(
            [str(exe), "--check-services"],
            check=True,
            env=env,
            creationflags=subprocess.CREATE_NO_WINDOW,
            timeout=20,
        )

    def open_view(name):
        label = index[name]["current"]["title"]

        def visible():
            return next(
                (
                    hwnd
                    for title, hwnd in children(win()).items()
                    if label in title and showing(hwnd)
                ),
                None,
            )

        run("--open", name)
        wait(visible, "missing view " + name, 50)
        ping(visible())
        return visible()

    wait(lambda: actor("system-services"), "missing sidecar", 40)
    sidecar = pid(actor("system-services"))
    assert not actor("settings")
    connect()
    connect()
    view = open_view("settings")
    for op in ("--disable", "--uninstall"):
        run(op, "settings", ok=False)
        assert actor("settings")
        ping(view)
    run("--stop", "settings")
    wait(lambda: not actor("settings"), "controller survived closing settings", 20)
    assert pid(actor("system-services")) == sidecar
    connect()
    print(
        "system plugin protected; pipe reconnect and headless service continuity PASS",
        flush=True,
    )
    models = root / "ai-v2.dat"
    assert not models.exists()
    models.write_bytes(b"synthetic damaged model configuration")
    tested = []
    for plugin in (
        "file-workspace",
        "markdown-editor",
        "dev-toys",
        "samba-manager",
        "video-downloader",
        "time-album",
        "clipboard-history",
        "lan-transfer",
        "image-editor",
        "drop-shelf",
    ):
        if plugin in index:
            open_view(plugin)
            tested.append(plugin)
    assert models.read_bytes() == b"synthetic damaged model configuration"
    assert pid(actor("system-services")) == sidecar and not actor("settings")
    assert tested
    print(
        "unrelated damaged AI settings leave views usable", tested, "PASS", flush=True
    )


if __name__ == "__main__":
    demo(Path(sys.argv[1]).resolve(strict=True), [], scenario=exercise)
