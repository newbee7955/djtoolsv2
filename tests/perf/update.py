"""Signed host release, loopback feed, portable swap, and rollback tests.

Confined to a disposable profile, private Win32 desktop, and loopback HTTP server.
Never mutates the user's real HKCU\\...\\Run autostart registry key.
CLI remains compatible with CONTRIBUTING.md:
    update.py <dj-core.exe> <dj-pack.exe> <local.key>

Coverage note:
- In-process here: dj-pack --host-release/--verify-host-release tamper & wrong-purpose
  rejection, real dj-core/dj-services loopback 302 release.json/release.sig fetch into
  native-v1/host-update/release.v1 (Online) or silent skip (Offline), loopback Range 206
  smoke check, --apply-portable swap/handover/user+profile retention/stage cleanup,
  tampered stage rejection, and real mid-swap failure rollback + restarted host ping.
- Covered by Rust unit tests (not duplicated here): full downloader Range resume
  (prefs::host_update::tests::loopback_resume_download_and_corrupt_cleanup), WM_APP + 16
  rail badge state (rail::view::tests), and unsaved-window exit refusal.
"""

import _winapi
import ctypes as c
import hashlib
import json
import os
import secrets
import subprocess
import sys
import threading
import time
from ctypes import wintypes as w
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.request import ProxyHandler, Request, build_opener
from zipfile import ZipFile

from run import (
    DWORD,
    PROCESS,
    STARTUP,
    JobDirectory,
    assign,
    close,
    create,
    demo,
    desktop,
    expect,
    find,
    killjob,
    resume,
    spawnjob,
    switch,
    thread_desk,
    wait,
    waitproc,
)
from run import fn as winfn
from tabs import pid, ping

u = c.WinDLL("user32", use_last_error=True)
k = c.WinDLL("kernel32", use_last_error=True)
WM_COMMAND = 0x0111
ID_PRIMARY = 1
EXIT_TRAY = 8
PROGRESS_CLASS = "Doujiao2.UpdateProgress"
GENERIC_READ = 0x80000000
FILE_SHARE_READ = 1
OPEN_EXISTING = 3
B = w.BOOL
H = w.HANDLE


def _dismiss_progress_modal(timeout=15):
    """Dismiss a Win32 update error dialog on our disposable desktop."""
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        dlg = find(PROGRESS_CLASS, None)
        if dlg:
            u.PostMessageW(dlg, WM_COMMAND, ID_PRIMARY, 0)
            return True
        time.sleep(0.05)
    return False


def _wait_job_proc(proc_hp, timeout=45):
    exit_code_fn = winfn(k, "GetExitCodeProcess", B, H, c.POINTER(DWORD))
    end = time.monotonic() + timeout
    while waitproc(proc_hp, 100) != 0:
        if time.monotonic() > end:
            raise RuntimeError("isolated update process timed out")
        _dismiss_progress_modal(timeout=0.05)
    code = DWORD()
    expect(exit_code_fn(proc_hp, c.byref(code)))
    return code.value


def _write_signed_tree(source, dest, version, hashes_template, pack, key, fault=None):
    dest.mkdir(parents=True, exist_ok=True)
    hashes = dict(hashes_template)
    hashes["version.txt"] = sha256(version).hexdigest()
    for rel in hashes_template:
        src = source / rel
        dst = dest / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        data = src.read_bytes()
        if fault == "binary" and rel == "dj-services.exe":
            data = data + b"altered"
        dst.write_bytes(data)
    (dest / "version.txt").write_bytes(version)
    sums = "".join(
        f"{checksum}  {path}\r\n" for path, checksum in sorted(hashes.items())
    ).encode("ascii")
    manifest = dest / "SHA256SUMS.txt"
    sig = dest / "SHA256SUMS.sig"
    manifest.write_bytes(sums)
    subprocess.run([pack, key, "--release", manifest, sig], check=True)
    if fault == "index":
        manifest.write_bytes(sums + b"\n")
    return hashes


def _start_loopback_server(manifest_bytes, sig_bytes, tag, zip_name, zip_bytes):
    hits = []
    lock = threading.Lock()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format, *args):  # noqa: A002
            return

        def do_GET(self):
            with lock:
                hits.append((self.path, self.headers.get("Range")))
            if self.path == "/releases/latest/download/release.json":
                self.send_response(302)
                self.send_header("Location", "/releases/cdn/release.json")
                self.send_header("Content-Length", "0")
                self.send_header("Connection", "close")
                self.end_headers()
                return
            if self.path == "/releases/cdn/release.json":
                self._send(200, manifest_bytes, [("Content-Encoding", "identity")])
                return
            if self.path == "/releases/latest/download/release.sig":
                self._send(200, sig_bytes)
                return
            if self.path == f"/releases/download/{tag}/{zip_name}":
                rng = self.headers.get("Range")
                if rng and rng.startswith("bytes=") and rng.endswith("-"):
                    start = int(rng[6:-1])
                    if 0 < start < len(zip_bytes):
                        body = zip_bytes[start:]
                        self._send(
                            206,
                            body,
                            [
                                (
                                    "Content-Range",
                                    f"bytes {start}-{len(zip_bytes) - 1}/{len(zip_bytes)}",
                                ),
                                ("Content-Encoding", "identity"),
                            ],
                        )
                        return
                self._send(200, zip_bytes, [("Content-Encoding", "identity")])
                return
            self._send(404, b"not found")

        def _send(self, code, body, extra=()):
            self.send_response(code)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            for k, v in extra:
                self.send_header(k, v)
            self.end_headers()
            self.wfile.write(body)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, hits, lock


def _make_release_manifest(
    root, pack, key, version, runtime_ver, runtime_abi, zip_path
):
    zip_bytes = zip_path.read_bytes()
    art = {
        "file": zip_path.name,
        "size": len(zip_bytes),
        "sha256": sha256(zip_bytes).hexdigest(),
    }
    setup_art = {
        "file": zip_path.stem + "-Setup.exe",
        "size": len(zip_bytes),
        "sha256": art["sha256"],
    }
    manifest = {
        "schema": 1,
        "generation": int(time.time()),
        "version": version.decode("ascii"),
        "tag": "v" + version.decode("ascii"),
        "runtimeVersion": runtime_ver,
        "runtimeAbi": runtime_abi,
        "notes": "Loopback end-to-end host update regression fixture",
        "artifacts": {
            "onlineZip": art,
            "offlineZip": art,
            "onlineSetup": setup_art,
            "offlineSetup": setup_art,
        },
    }
    manifest_bytes = json.dumps(manifest, indent=2).encode("utf-8")
    m_path = root / "release.json"
    s_path = root / "release.sig"
    m_path.write_bytes(manifest_bytes)
    subprocess.run([pack, key, "--host-release", m_path, s_path], check=True)
    subprocess.run([pack, key, "--verify-host-release", m_path, s_path], check=True)
    # Tampered manifest must be rejected by --verify-host-release.
    bad_m = root / "release-bad.json"
    bad_m.write_bytes(manifest_bytes.replace(b"regression", b"tampered!!"))
    assert (
        subprocess.run(
            [pack, key, "--verify-host-release", bad_m, s_path],
            check=False,
        ).returncode
        != 0
    ), "tampered release.json was accepted"
    # Wrong-purpose signature (--release instead of --host-release) must be rejected.
    wrong_s = root / "wrong-purpose.sig"
    subprocess.run([pack, key, "--release", m_path, wrong_s], check=True)
    assert (
        subprocess.run(
            [pack, key, "--verify-host-release", m_path, wrong_s],
            check=False,
        ).returncode
        != 0
    ), "wrong-purpose signature was accepted"
    return manifest, manifest_bytes, s_path.read_bytes(), zip_bytes


def _is_online_dir(source):
    return (source / "plugins.json").is_file() and (source / "plugins.sig").is_file()


def _runtime_info(source):
    for dll in sorted((source / "runtime").glob("*/dj_gpui_v1.dll")):
        return dll.parent.name, hashlib.sha256(dll.read_bytes()).hexdigest()
    raise RuntimeError(f"missing runtime dj_gpui_v1.dll under {source}")


def _build_zip(root, name, prefix, tree):
    path = root / name
    with ZipFile(path, "w") as z:
        for p in sorted(tree.rglob("*")):
            if p.is_file():
                z.write(p, f"{prefix}/{p.relative_to(tree).as_posix()}")
    return path


def _test_tampered_and_rollback(
    old_app, stage_bad_bin, stage_bad_sums, stage_rb, scratch, release, core_hash
):
    sums_sig_before = (old_app / "SHA256SUMS.sig").read_bytes()
    user_file = old_app / "user-notes.txt"
    assert user_file.read_bytes() == b"keep non-managed user file"

    desk_name = "dj-updneg-" + secrets.token_hex(6)
    profile = "updneg-" + secrets.token_hex(5)
    local = scratch / "neg-local"
    roam = scratch / "neg-roam"
    local.mkdir(exist_ok=True)
    roam.mkdir(exist_ok=True)
    old_local = os.environ.get("LOCALAPPDATA")
    old_roam = os.environ.get("APPDATA")
    os.environ["LOCALAPPDATA"] = str(local)
    os.environ["APPDATA"] = str(roam)
    old_desk = thread_desk(k.GetCurrentThreadId())
    desk = expect(desktop(desk_name, None, None, 0, 0x01FF, None))
    job = expect(spawnjob(None, None))
    try:
        expect(switch(desk))

        def run_stage(stage, timeout=45):
            exe = stage / "dj-core.exe"
            cmd = subprocess.list2cmdline(
                [
                    str(exe),
                    "--batch",
                    "--profile",
                    profile,
                    "--apply-portable",
                    str(old_app),
                ]
            )
            s = STARTUP()
            s.cb = c.sizeof(s)
            s.lpDesktop = desk_name
            proc = PROCESS()
            expect(
                create(
                    str(exe),
                    c.create_unicode_buffer(cmd),
                    None,
                    None,
                    False,
                    0x08000004,
                    None,
                    str(stage),
                    c.byref(s),
                    c.byref(proc),
                )
            )
            try:
                if not assign(job, proc.hp):
                    raise RuntimeError("fixture job refused")
                assert resume(proc.ht) != 0xFFFFFFFF
                return _wait_job_proc(proc.hp, timeout=timeout)
            finally:
                close(proc.ht)
                close(proc.hp)

        # 1. Tampered binary and tampered SHA256SUMS.txt must be rejected without touching old_app.
        for label, stage in [("binary", stage_bad_bin), ("manifest", stage_bad_sums)]:
            rc = run_stage(stage, timeout=30)
            assert rc != 0, f"tampered {label} stage was accepted"
            assert (old_app / "version.txt").read_bytes().strip() == release
            assert (
                sha256((old_app / "dj-core.exe").read_bytes()).hexdigest() == core_hash
            )
            assert (old_app / "SHA256SUMS.sig").read_bytes() == sums_sig_before
            assert user_file.read_bytes() == b"keep non-managed user file"

        # 2. Real mid-swap failure: hold a share-read handle on dependencies.txt
        # (not in probe_locks) so Phase A fails mid-swap and restores old_app.
        dep = old_app / "dependencies.txt"
        assert dep.is_file(), "expected dependencies.txt for mid-swap rollback test"
        handle = _winapi.CreateFile(
            str(dep), GENERIC_READ, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0
        )
        try:
            rc = run_stage(stage_rb, timeout=45)
        finally:
            _winapi.CloseHandle(handle)
        assert rc != 0, "mid-swap failure unexpectedly succeeded"
        assert (old_app / "version.txt").read_bytes().strip() == release
        assert sha256((old_app / "dj-core.exe").read_bytes()).hexdigest() == core_hash
        assert (old_app / "SHA256SUMS.sig").read_bytes() == sums_sig_before
        assert user_file.read_bytes() == b"keep non-managed user file"
        # apply_portable restarts the rolled-back old host; verify it is alive before exit.
        wait(
            lambda: find(f"Doujiao2.Manager.{profile}", None),
            "rolled-back host did not restart",
            30,
        )
        mgr = find(f"Doujiao2.Manager.{profile}", None)
        ping(mgr)
        u.PostMessageW(mgr, WM_COMMAND, EXIT_TRAY, 0)
        wait(
            lambda: not find(f"Doujiao2.Manager.{profile}", None),
            "rolled-back host exit",
            20,
        )
    finally:
        killjob(job, 14)
        close(job)
        switch(old_desk)
        winfn(u, "CloseDesktop", B, H)(desk)
        if old_local is None:
            os.environ.pop("LOCALAPPDATA", None)
        else:
            os.environ["LOCALAPPDATA"] = old_local
        if old_roam is None:
            os.environ.pop("APPDATA", None)
        else:
            os.environ["APPDATA"] = old_roam


def test(core, pack, key):
    source = core.parent
    online = _is_online_dir(source)
    rt_ver, rt_abi = _runtime_info(source)
    release = (source / "version.txt").read_bytes().strip()
    if b"-" in release:
        higher = release.split(b"-", 1)[0]
    else:
        base, patch = release.rsplit(b".", 1)
        higher = base + b"." + str(int(patch) + 1).encode("ascii")

    with JobDirectory(prefix="dj-update-test-") as temp:
        root = Path(temp).resolve()
        files = [
            p
            for p in sorted(source.rglob("*"))
            if p.is_file()
            and p.name not in {"SHA256SUMS.txt", "SHA256SUMS.sig", "version.txt"}
        ]
        hashes_template = {
            p.relative_to(source).as_posix(): sha256(p.read_bytes()).hexdigest()
            for p in files
        }
        core_hash = hashes_template["dj-core.exe"]

        old_app = root / "portable-app"
        _write_signed_tree(source, old_app, release, hashes_template, pack, key)
        user_file = old_app / "user-notes.txt"
        user_file.write_bytes(b"keep non-managed user file")

        stage_next = old_app / ".dj-update-stage-next"
        _write_signed_tree(source, stage_next, higher, hashes_template, pack, key)

        stage_bad_bin = old_app / ".dj-update-stage-badbin"
        _write_signed_tree(
            source, stage_bad_bin, higher, hashes_template, pack, key, fault="binary"
        )
        stage_bad_sums = old_app / ".dj-update-stage-badsums"
        _write_signed_tree(
            source, stage_bad_sums, higher, hashes_template, pack, key, fault="index"
        )
        stage_rb = old_app / ".dj-update-stage-rollback"
        _write_signed_tree(source, stage_rb, higher, hashes_template, pack, key)

        zip_name = f"Doujiao2-{higher.decode('ascii')}-win-x64.zip"
        next_zip = _build_zip(root, zip_name, "Doujiao2-Test", stage_next)
        manifest, manifest_bytes, sig_bytes, zip_bytes = _make_release_manifest(
            root, pack, key, higher, rt_ver, rt_abi, next_zip
        )

        server, hits, lock = _start_loopback_server(
            manifest_bytes, sig_bytes, manifest["tag"], zip_name, zip_bytes
        )
        port = server.server_address[1]
        old_source_env = os.environ.get("DOUJIAO_HOST_SOURCE")
        os.environ["DOUJIAO_HOST_SOURCE"] = f"http://127.0.0.1:{port}/releases"
        try:

            def scenario(start, job, data, profile, win, original, samples):
                def services():
                    return find(f"Doujiao2.Native.{profile}.system-services", None)

                wait(services, "old background process", 40)

                if online:
                    cache_file = data / "native-v1/host-update/release.v1"
                    wait(
                        cache_file.is_file,
                        "online host did not fetch release.v1 from loopback",
                        25,
                    )
                    raw_cache = cache_file.read_bytes()
                    assert raw_cache[:64] == sig_bytes
                    assert raw_cache[64:] == manifest_bytes
                    with lock:
                        paths = [p for p, _ in hits]
                    assert "/releases/latest/download/release.json" in paths
                    assert "/releases/cdn/release.json" in paths
                    assert "/releases/latest/download/release.sig" in paths
                    print(
                        "loopback 302 release.json/release.sig fetch & verify PASS",
                        flush=True,
                    )
                else:
                    cache_file = data / "native-v1/host-update/release.v1"
                    assert not cache_file.exists(), (
                        "offline host unexpectedly wrote release.v1"
                    )
                    with lock:
                        assert not hits, (
                            f"offline host unexpectedly contacted update source: {hits}"
                        )
                    print(
                        "offline edition skips automatic startup check by default PASS",
                        flush=True,
                    )

                old_pid, before_svc = pid(win()), pid(services())
                # Clean handover via --apply-portable on the same portable directory.
                start(
                    "--apply-portable",
                    str(old_app),
                    application=stage_next / "dj-core.exe",
                )
                wait(
                    lambda: win() and pid(win()) not in (0, old_pid),
                    "old manager did not exit or new manager did not start",
                    90,
                )
                wait(
                    lambda: services() and pid(services()) not in (0, before_svc),
                    "new service did not start",
                    40,
                )
                ping(win())
                assert (old_app / "version.txt").read_bytes().strip() == higher
                assert user_file.read_bytes() == b"keep non-managed user file"
                assert (data / "documents/文档 000.md").is_file()
                assert (
                    sha256((old_app / "dj-core.exe").read_bytes()).hexdigest()
                    == core_hash
                )
                wait(lambda: not stage_next.exists(), "stage dir not cleaned up", 20)
                wait(
                    lambda: (
                        not any(
                            p.name.startswith(".dj-rollback-")
                            for p in old_app.iterdir()
                        )
                    ),
                    "rollback dir not cleaned up",
                    20,
                )
                print(
                    "portable in-place swap, clean handover, user file and profile retention PASS",
                    flush=True,
                )

            demo(old_app / "dj-core.exe", [], scenario=scenario)

            # Smoke-check loopback Range 206 support (full downloader resume is
            # covered by prefs::host_update::tests::loopback_resume_download_and_corrupt_cleanup).
            offset = max(1, min(128, len(zip_bytes) - 1))
            range_url = f"http://127.0.0.1:{port}/releases/download/{manifest['tag']}/{zip_name}"
            req = Request(range_url, headers={"Range": f"bytes={offset}-"})
            with build_opener(ProxyHandler({})).open(req, timeout=10) as resp:
                assert resp.status == 206, f"expected HTTP 206, got {resp.status}"
                expected_cr = f"bytes {offset}-{len(zip_bytes) - 1}/{len(zip_bytes)}"
                assert resp.headers.get("Content-Range") == expected_cr
                assert resp.read() == zip_bytes[offset:]
            print("loopback Range 206 partial-content smoke check PASS", flush=True)

            # Reset old_app back to original release for negative/rollback tests on a private desktop.
            _write_signed_tree(source, old_app, release, hashes_template, pack, key)
            user_file.write_bytes(b"keep non-managed user file")
            _test_tampered_and_rollback(
                old_app,
                stage_bad_bin,
                stage_bad_sums,
                stage_rb,
                root,
                release,
                core_hash,
            )
            print(
                "signed release manifest rejection, tampered stage rejection, mid-swap rollback PASS",
                flush=True,
            )
        finally:
            server.shutdown()
            server.server_close()
            if old_source_env is None:
                os.environ.pop("DOUJIAO_HOST_SOURCE", None)
            else:
                os.environ["DOUJIAO_HOST_SOURCE"] = old_source_env


if __name__ == "__main__":
    test(*(Path(p).resolve(strict=True) for p in sys.argv[1:4]))
