"""Render the real Setup wizard on its own desktop, stop before installation."""

import argparse
import ctypes as c
import os
import secrets
import subprocess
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


def _silent_run(exe, *args, cwd, env):
    subprocess.run(
        [str(exe), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", *args],
        cwd=cwd,
        env=env,
        creationflags=subprocess.CREATE_NO_WINDOW,
        timeout=240,
        check=True,
    )


def _uninstall_if_present(app_dir, cwd, env):
    uninstaller = app_dir / "uninstall" / "unins000.exe"
    if uninstaller.is_file():
        _silent_run(uninstaller, cwd=cwd, env=env)


def check_ui(installer, out, upgrade_from=None):
    out.mkdir(parents=True, exist_ok=True)
    with JobDirectory(prefix="dj2-wizard-") as temp, ExitStack() as stack:
        name = "dj2-setup-" + secrets.token_hex(6)
        env = dict(os.environ)
        for key in ("LOCALAPPDATA", "APPDATA", "TEMP", "TMP"):
            os.environ[key] = temp
            env[key] = temp
        app_dir = Path(temp).resolve() / "豆角 2.0"
        if upgrade_from is not None:
            _silent_run(upgrade_from, f"/DIR={app_dir}", cwd=temp, env=env)
            stack.callback(_uninstall_if_present, app_dir, temp, env)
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
        args = [str(installer), "/SP-"]
        if upgrade_from is None:
            args.append("/DIR=" + str(app_dir))
        cmd = subprocess.list2cmdline(args)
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
        if upgrade_from is not None:
            time.sleep(0.55)
            visible = visible_controls(wizard)
            controls = {label: h for kind, label, h in visible if "Button" in kind}
            text = "\n".join(label for _, label, _ in visible)
            print("upgrade-0", title(wizard), list(controls), flush=True)
            capture(wizard).save(out / "wizard-upgrade-0.png")
            assert "安装位置" not in text and "在桌面创建快捷方式" not in text, text
            assert "准备升级" in text and str(app_dir) in text, text
            if not any(label.startswith("升级") for label in controls):
                raise RuntimeError("Expected the upgrade ready page")
            print(
                "Upgrade wizard skipped wpSelectDir and wpSelectTasks PASS", flush=True
            )
            return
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
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("installer", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument(
        "--upgrade-from",
        type=Path,
        help="Install this previous Setup first to verify upgrade skips dir/task pages",
    )
    opts = parser.parse_args()
    prior = opts.upgrade_from.resolve(strict=True) if opts.upgrade_from else None
    check_ui(opts.installer.resolve(strict=True), opts.out.resolve(), prior)
