"""Render the real Setup wizard on its own desktop, stop before installation."""

import ctypes as c
import os
import secrets
import subprocess
import sys
import time
from contextlib import ExitStack
from pathlib import Path

from run import (
    PROCESS,
    STARTUP,
    B,
    H,
    JobDirectory,
    assign,
    close,
    create,
    desktop,
    expect,
    find,
    fn,
    k,
    killjob,
    resume,
    spawnjob,
    switch,
    thread_desk,
    u,
    w,
    wait,
)
from tabs import capture, showing, title


def visible_controls(window):
    visible = []

    @c.WINFUNCTYPE(B, H, w.LPARAM)
    def collect(h, _):
        kind = c.create_unicode_buffer(96)
        u.GetClassNameW(h, kind, len(kind))
        if showing(h):
            visible.append((kind.value, title(h), h))
        return True

    u.EnumChildWindows(window, collect, 0)
    return visible


def check_edition(installer, wizard, visible):
    online = "-Online-win-x64" in installer.stem
    text = "\n".join(label for _, label, _ in visible)
    assert ("在线版" in title(wizard)) == online, title(wizard)
    assert ("不预装插件" in text) == online, text
    assert ("16 个插件" in text) != online, text
    print("Installation page matches ZIP edition PASS", flush=True)


def check_ui(installer, out):
    out.mkdir(parents=True, exist_ok=True)
    with JobDirectory(prefix="dj2-wizard-") as temp, ExitStack() as stack:
        name = "dj2-setup-" + secrets.token_hex(6)
        for key in ("LOCALAPPDATA", "APPDATA", "TEMP", "TMP"):
            os.environ[key] = temp
        old = thread_desk(k.GetCurrentThreadId())
        desk = expect(desktop(name, None, None, 0, 0x01FF, None))
        stack.callback(fn(u, "CloseDesktop", B, H), desk)
        expect(switch(desk))
        stack.callback(switch, old)
        job = expect(spawnjob(None, None))
        stack.callback(close, job)
        startup = STARTUP()
        startup.cb = c.sizeof(startup)
        startup.lpDesktop = name
        proc = PROCESS()
        cmd = subprocess.list2cmdline(
            [str(installer), "/SP-", "/DIR=" + str(Path(temp).resolve() / "豆角 2.0")]
        )
        expect(
            create(
                str(installer),
                c.create_unicode_buffer(cmd),
                None,
                None,
                False,
                0x08000004,
                None,
                temp,
                c.byref(startup),
                c.byref(proc),
            )
        )
        stack.callback(close, proc.hp)
        stack.callback(close, proc.ht)
        if not assign(job, proc.hp):
            fn(k, "TerminateProcess", B, H, w.DWORD)(proc.hp, 15)
            raise RuntimeError("Test job assignment failed")
        stack.callback(time.sleep, 1)
        stack.callback(killjob, job, 14)
        resume(proc.ht)
        wait(lambda: showing(find("TWizardForm", None)), "setup wizard")
        wizard = find("TWizardForm", None)
        for n in range(3):
            time.sleep(0.55)
            visible = visible_controls(wizard)
            controls = {label: h for kind, label, h in visible if "Button" in kind}
            print(n, title(wizard), list(controls), flush=True)
            capture(wizard).save(out / f"wizard-{n}.png")
            if n == 0:
                check_edition(installer, wizard, visible)
            if n == 2:
                if not any(label.startswith("安装") for label in controls):
                    raise RuntimeError("Expected the ready page")
                return
            next_button = next(
                h for label, h in controls.items() if label.startswith("下一步")
            )
            expect(u.PostMessageW(next_button, 0xF5, 0, 0))


if __name__ == "__main__":
    check_ui(Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]).resolve())
