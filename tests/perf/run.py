"""Paired GPUI perf harness, limited to its own Win32 desktop, temporary data and Job."""

import argparse
import ctypes as c
import hashlib
import json
import math
import os
import secrets
import statistics
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from ctypes import wintypes as w
from pathlib import Path

u = c.WinDLL("user32", use_last_error=True)
k = c.WinDLL("kernel32", use_last_error=True)


class STARTUP(c.Structure):
    _fields_ = (
        [
            ("cb", w.DWORD),
            ("lpReserved", w.LPWSTR),
            ("lpDesktop", w.LPWSTR),
            ("lpTitle", w.LPWSTR),
        ]
        + [(f"n{x}", w.DWORD) for x in range(8)]
        + [
            ("wShowWindow", w.WORD),
            ("cbReserved2", w.WORD),
            ("lpReserved2", c.c_void_p),
            ("hStdInput", w.HANDLE),
            ("hStdOutput", w.HANDLE),
            ("hStdError", w.HANDLE),
        ]
    )


class PROCESS(c.Structure):
    _fields_ = [("hp", w.HANDLE), ("ht", w.HANDLE), ("pid", w.DWORD), ("tid", w.DWORD)]


def fn(dll, name, out, *types):
    f = getattr(dll, name)
    f.argtypes = list(types)
    f.restype = out
    return f


def expect(ok):
    if not ok:
        raise c.WinError(c.get_last_error())
    return ok


H = w.HANDLE
S = w.LPCWSTR
DWORD = w.DWORD
B = w.BOOL
P = c.c_void_p
desktop = fn(u, "CreateDesktopW", H, S, S, P, DWORD, DWORD, P)
switch = fn(u, "SetThreadDesktop", B, H)
thread_desk = fn(u, "GetThreadDesktop", H, DWORD)
close = fn(k, "CloseHandle", B, H)
create = fn(
    k,
    "CreateProcessW",
    B,
    S,
    w.LPWSTR,
    P,
    P,
    B,
    DWORD,
    P,
    S,
    c.POINTER(STARTUP),
    c.POINTER(PROCESS),
)
spawnjob = fn(k, "CreateJobObjectW", H, P, S)
assign = fn(k, "AssignProcessToJobObject", B, H, H)
resume = fn(k, "ResumeThread", DWORD, H)
killjob = fn(k, "TerminateJobObject", B, H, DWORD)
waitproc = fn(k, "WaitForSingleObject", DWORD, H, DWORD)
find = fn(u, "FindWindowW", w.HWND, S, S)


def wait(fn, why, timeout=27):
    end = time.monotonic() + timeout
    while not fn():
        if time.monotonic() > end:
            raise RuntimeError(why)
        time.sleep(0.04)


def upgrade_test(start, job, root, profile, win, core, samples):
    def digest(p):
        return hashlib.sha256(p.read_bytes()).hexdigest()

    def check(*args, ok=True):
        p = start(*args)
        assert waitproc(p.hp, 70000) == 0, args
        result = DWORD()
        expect(fn(k, "GetExitCodeProcess", B, H, P)(p.hp, c.byref(result)))
        assert (result.value == 0) == ok, (args, result.value)

    def handle(target):
        return find("Doujiao2.Native." + profile + "." + target, None)

    def window_pid(hwnd):
        value = DWORD()
        if hwnd:
            u.GetWindowThreadProcessId(hwnd, c.byref(value))
        return value.value

    def visible(version=None, check_peer=()):
        found = []
        peers = {}

        def inspect(hwnd, _data):
            title = c.create_unicode_buffer(180)
            u.GetWindowTextW(hwnd, title, 180)
            if (
                u.IsWindowVisible(hwnd)
                and "豆角 2.0" in title.value
                and "Preview 6" in title.value
                and (not version or version in title.value)
            ):
                pid = window_pid(hwnd)
                found.append(pid)
                peers[pid] = hwnd
            return True

        u.EnumWindows(c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)(inspect), 0)
        for pid in check_peer:
            # WM_NULL on the same peer HWND validates its message loop after
            # switching the target. Never send synthetic clicks to the user.
            outcome = c.c_size_t()
            send = fn(
                u,
                "SendMessageTimeoutW",
                c.c_ssize_t,
                w.HWND,
                w.UINT,
                w.WPARAM,
                w.LPARAM,
                w.UINT,
                w.UINT,
                P,
            )
            assert send(peers[pid], 0, 0, 0, 0x02, 8000, c.byref(outcome)), (
                "stalled peer"
            )
        return set(found)

    def identity(app):
        hwnd = handle(app)
        return hwnd, window_pid(hwnd)

    def state():
        return json.loads((root / "native-v1" / "apps.json").read_bytes())

    def open_app(app):
        check("--open", app)
        wait(lambda: handle(app), "no controller " + app, 35)

    ids = ["file-workspace", "dev-toys"]
    engine = core.parent / "runtime" / "1.0.0" / "dj-ui.exe"
    original = (digest(core), digest(engine))
    for app in ids:
        open_app(app)
    wait(lambda: len(visible()) == 2, "two windows missing", 45)
    print("both GPUI windows opened", flush=True)
    for target, peer in zip(ids, ids[::-1]):
        keeper = identity(peer)
        uis = visible()
        sample = samples / (target + "-2.1.1.djn")
        assert sample.is_file()
        check("--upgrade", str(sample))
        assert state()[target]["current"]["version"] == "2.1.1"
        wait(lambda: len(visible()) == 1, "old window not closed", 20)
        assert identity(peer) == keeper and visible() <= uis
        kept = visible()
        open_app(target)
        wait(
            lambda: len(visible()) == 2 and len(visible("2.1.1")) == 1,
            "upgraded window title",
            45,
        )
        assert visible(check_peer=kept) >= kept
        check("--rollback", target)
        assert state()[target]["current"]["version"] == "2.2.0"
        assert identity(peer) == keeper
        open_app(target)
        wait(lambda: len(visible()) == 2 and not visible("2.1.1"), "rollback title", 45)
        assert visible(check_peer=kept) >= kept
        assert (digest(core), digest(engine)) == original
        print(
            target,
            "upgrade and rollback visible. Peer controller and UI PIDs stable, UI responds, host and runtime unchanged",
            flush=True,
        )
    check("--uninstall", ids[1])
    wait(lambda: len(visible()) == 1, "peer window missing")
    assert ids[1] not in state() and identity(ids[0])[1] > 0
    check("--verify")
    check("--install", str(core.parent / "plugins" / (ids[1] + "-2.2.0.djn")))
    open_app(ids[1])
    wait(lambda: len(visible()) == 2, "reinstall window", 45)
    assert (digest(core), digest(engine)) == original
    print("one removed and reinstalled, second stayed live", flush=True)


class JobDirectory(tempfile.TemporaryDirectory):
    """Wait for the last image mapping or scanner to release our test directory."""

    @classmethod
    def _rmtree(cls, name, *args, **kwargs):
        # Signed worker cache paths contain two 64-character digests and may
        # exceed MAX_PATH. The prefix is used only for our own temporary tree,
        # never for paths passed to the application under test.
        if os.name == "nt" and not name.startswith("\\\\?\\"):
            name = "\\\\?\\" + os.path.abspath(name)
        return super()._rmtree(name, *args, **kwargs)

    def cleanup(self):
        for attempt in range(20):
            try:
                return super().cleanup()
            except OSError as exc:
                if getattr(exc, "winerror", 0) not in (5, 32, 145) or attempt == 19:
                    raise
                time.sleep(0.25)


def demo(
    core,
    apps,
    samples=None,
    scenario=None,
    launch_args=("--hidden",),
    observe_startup=None,
):
    name = "dj-test-" + secrets.token_hex(6)
    profile = "perf-" + secrets.token_hex(6)
    with (
        JobDirectory(prefix="djbench-") as scratch,
        ExitStack() as stack,
    ):
        os.environ["LOCALAPPDATA"] = scratch
        roaming = Path(scratch) / "Roaming"
        roaming.mkdir()
        os.environ["APPDATA"] = str(roaming)
        old = thread_desk(k.GetCurrentThreadId())
        desk = expect(desktop(name, None, None, 0, 0x01FF, None))
        stack.callback(fn(u, "CloseDesktop", B, H), desk)
        expect(switch(desk))
        stack.callback(switch, old)
        job = expect(spawnjob(None, None))
        stack.callback(close, job)

        def finish_job():
            # Kill only this disposable job. Wait for its mappings to close
            # before TemporaryDirectory attempts to remove the signed binaries.
            killjob(job, 14)
            query = fn(k, "QueryInformationJobObject", B, H, DWORD, P, DWORD, P)
            pids = (c.c_size_t * 256)()
            until = time.monotonic() + 15
            while time.monotonic() < until:
                if (
                    query(job, 3, pids, c.sizeof(pids), None)
                    and c.cast(pids, c.POINTER(DWORD))[0] == 0
                ):
                    break
                time.sleep(0.12)
            time.sleep(1.1)

        stack.callback(finish_job)

        def start(*args, application=core):
            cmd = subprocess.list2cmdline(
                [str(application), "--batch", "--profile", profile, *args]
            )
            s = STARTUP()
            s.cb = c.sizeof(s)
            s.lpDesktop = name
            proc = PROCESS()
            expect(
                create(
                    str(application),
                    c.create_unicode_buffer(cmd),
                    None,
                    None,
                    False,
                    0x08000004,
                    None,
                    str(application.parent),
                    c.byref(s),
                    c.byref(proc),
                )
            )
            stack.callback(close, proc.ht)
            stack.callback(close, proc.hp)
            if not assign(job, proc.hp):
                fn(k, "TerminateProcess", B, H, DWORD)(proc.hp, 15)
                raise RuntimeError("fixture job refused")
            assert resume(proc.ht) != 0xFFFFFFFF
            return proc

        if os.environ.get("DJ_BENCH_TIMING") == "1":
            (Path(scratch) / "Doujiao2" / "profiles" / profile).mkdir(parents=True)
        begin = time.perf_counter()
        p = start("--init")
        assert waitproc(p.hp, 80000) == 0
        init_ms = (time.perf_counter() - begin) * 1000
        root = Path(scratch) / "Doujiao2" / "profiles" / profile
        available = set(json.loads((root / "native-v1" / "apps.json").read_bytes()))
        assert scenario or available == {
            "dev-toys",
            "file-workspace",
        }
        if observe_startup:
            installed_bytes = sum(
                f.stat().st_size for f in root.rglob("*") if f.is_file()
            )
        documents = root / "documents"
        documents.mkdir(exist_ok=True)
        for i in range(120):
            (documents / f"文档 {i:03d}.md").write_text(
                "# fixture\n" + "item " * 80, encoding="utf8"
            )
        begin = time.perf_counter()
        manager = start(*launch_args)

        def win():
            return find("Doujiao2.Manager." + profile, None)

        if observe_startup:
            observe_startup(win, begin, init_ms, installed_bytes, profile)
        wait(win, "native manager")
        time.sleep(0.4)
        if scenario or samples:
            (scenario or upgrade_test)(start, job, root, profile, win, core, samples)
            expect(u.PostMessageW(win(), 0x111, 8, 0))
            if waitproc(manager.hp, 30000) != 0:

                def inspect(h, data):
                    label = c.create_unicode_buffer(200)
                    u.GetWindowTextW(h, label, 200)
                    if label.value and u.IsWindowVisible(h):
                        print("quit timeout", label.value, flush=True)
                    return True

                u.EnumWindows(c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)(inspect), 0)
                raise AssertionError("tray exit timed out")
            time.sleep(0.5)
            return
        base = memory(job)
        readings = []
        for app in apps:
            f = root / (app + ".log")
            os.environ["DJ_PERF"] = str(f)
            t0 = time.time_ns() // 1000
            launcher = start("--open", app)
            wait(
                lambda trace=f: trace.exists() and trace.stat().st_size > 5,
                "renderer trace " + app,
                60,
            )
            t1, _pid, lat = f.read_text().split(" ", 2)
            latencies = json.loads(lat)
            assert len(latencies) == 24
            assert waitproc(launcher.hp, 20000) == 0
            time.sleep(0.65)
            samples = [memory(job) for _ in range(3)]
            mem = {k: statistics.median(s[k] for s in samples) for k in samples[0]}
            readings.append(
                dict(
                    plugin=app,
                    start_ms=(int(t1) - t0) / 1000,
                    samples_us=latencies,
                    **mem,
                )
            )
        expect(u.PostMessageW(win(), 0x111, 8, 0))
        assert waitproc(manager.hp, 30000) == 0
        time.sleep(0.4)
        return {"idle": base, "open": readings}


def memory(job, only_pid=None):
    class Counters(c.Structure):
        _fields_ = [("cb", DWORD), ("PageFaultCount", DWORD)] + [
            (name, c.c_size_t)
            for name in (
                "PeakWorkingSetSize",
                "WorkingSetSize",
                "QuotaPeakPagedPoolUsage",
                "QuotaPagedPoolUsage",
                "QuotaPeakNonPagedPoolUsage",
                "QuotaNonPagedPoolUsage",
                "PagefileUsage",
                "PeakPagefileUsage",
                "PrivateUsage",
            )
        ]

    pids = (c.c_size_t * 256)()
    expect(
        fn(k, "QueryInformationJobObject", B, H, DWORD, P, DWORD, P)(
            job, 3, pids, c.sizeof(pids), None
        )
    )
    n = c.cast(pids, c.POINTER(DWORD))[1]
    assert 0 < n < 255
    private = resident = total = 0
    for pid in list(pids)[1 : n + 1]:
        if only_pid is not None and only_pid != pid:
            continue
        h = expect(fn(k, "OpenProcess", H, DWORD, B, DWORD)(0x0410, False, pid))
        try:
            info = Counters()
            info.cb = c.sizeof(info)
            expect(
                fn(k, "K32GetProcessMemoryInfo", B, H, P, DWORD)(
                    h, c.byref(info), info.cb
                )
            )
            private += info.PrivateUsage
            resident += info.WorkingSetSize
        finally:
            close(h)
        total += 1
    if only_pid is not None:
        assert total == 1, "Window owner is not in the isolated job"
    time.sleep(0.08)
    return {
        "processes": total,
        "private_mib": private / 1048576,
        "ws_mib": resident / 1048576,
    }


def describe(results):
    for version in sorted({v["version"] for v in results}):
        for app in ["file-workspace", "dev-toys", "both"]:
            points = [
                v["open"][-1]
                for v in results
                if v["version"] == version
                and ("both" if len(v["open"]) > 1 else v["open"][-1]["plugin"]) == app
            ]
            if not points:
                continue

            def med(field, points=points):
                return round(statistics.median(x[field] for x in points), 2)

            ls = sorted(n / 1000 for x in points for n in x["samples_us"])
            print(
                version,
                app,
                len(points),
                med("processes"),
                med("start_ms"),
                med("private_mib"),
                med("ws_mib"),
                round(statistics.median(ls), 2),
                round(ls[math.ceil(0.95 * len(ls)) - 1], 2),
                "over33",
                sum(v > 33.33 for v in ls),
                len(ls),
                flush=True,
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dest", type=Path)
    parser.add_argument("builds", nargs="*", type=Path)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--case", choices=["one", "two", "both", "all"], default="all")
    parser.add_argument("--upgrade", type=Path)
    args = parser.parse_args()
    if args.upgrade:
        demo((args.builds[0] / "dj-core.exe").resolve(), [], args.upgrade.resolve())
        sys.exit(0)
    if not args.builds:
        describe([json.loads(line) for line in args.dest.read_text().splitlines()])
        sys.exit(0)
    results = []
    with args.dest.open("x", encoding="utf8") as f:
        for i in range(args.rounds):
            for case, app in [
                ("one", ["file-workspace"]),
                ("two", ["dev-toys"]),
                ("both", ["file-workspace", "dev-toys"]),
            ]:
                if args.case not in ["all", case]:
                    continue
                for path in args.builds if i % 2 == 0 else args.builds[::-1]:
                    print(path.name, i + 1, case, "begin", flush=True)
                    point = dict(
                        round=i + 1,
                        version=path.name,
                        **demo((path / "dj-core.exe").resolve(), app),
                    )
                    f.write(json.dumps(point) + "\n")
                    f.flush()
                    results.append(point)
                    describe([point])
    describe(results)
