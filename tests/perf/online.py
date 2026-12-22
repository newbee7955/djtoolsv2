"""Signed online release checks, entirely on loopback and private profiles."""

import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

from run import demo, expect, find, u, wait
from tabs import control, showing, shot, title, type_in, capture


class Endpoint(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        try:
            self.serve()
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            pass

    def serve(self):
        s = self.server
        name = self.path.split("/")[-1]
        path = s.files.get(self.path)
        if self.path in (
            "/releases/latest/download/plugins.json",
            "/releases/latest/download/plugins.sig",
        ):
            self.send_response(302)
            self.send_header("Location", f"/releases/download/{s.tag}/{name}")
            self.end_headers()
            return
        if not path or s.mode == "offline":
            self.send_error(404)
            return
        if name.endswith(".zip"):
            s.attempts.append(name)
            if s.mode == "flaky" and len(s.attempts) == 1:
                self.send_error(503)
                return
            if s.mode == "skip" and name.startswith("markdown-editor-"):
                self.send_error(503)
                return
        offset = 0
        if self.headers.get("Range"):
            offset = int(self.headers["Range"].split("=")[1].rstrip("-"))
            s.ranges.append((name, offset))
            if s.mode == "restart":
                offset = 0
        size = path.stat().st_size
        self.send_response(206 if offset else 200)
        if offset:
            first = offset + 1 if s.mode == "bad-range" else offset
            self.send_header("Content-Range", f"bytes {first}-{size - 1}/{size}")
        self.send_header("Content-Length", str(size - offset))
        self.end_headers()
        with path.open("rb") as f:
            f.seek(offset)
            while chunk := f.read(32768):
                if (s.mode == "tamper" and name.endswith(".zip")) or (
                    s.mode == "signature" and name == "plugins.sig"
                ):
                    chunk = bytes([chunk[0] ^ 1]) + chunk[1:]
                self.wfile.write(chunk)
                if name.endswith(".zip"):
                    if s.mode == "cut" or (s.mode == "flaky" and len(s.attempts) == 2):
                        return
                    if s.mode == "slow":
                        time.sleep(0.035)


@contextmanager
def mirror(assets):
    with ThreadingHTTPServer(("127.0.0.1", 0), Endpoint) as s:
        s.tag = assets.name
        s.files = {
            f"/releases/download/{p.parent.name}/{p.name}": p
            for p in assets.parent.glob("*/*")
            if p.suffix in (".json", ".zip", ".sig")
        }
        s.mode = ""
        s.attempts = []
        s.ranges = []
        thread = threading.Thread(target=s.serve_forever, daemon=True)
        thread.start()
        try:
            os.environ["DOUJIAO_PLUGIN_SOURCE"] = (
                f"http://127.0.0.1:{s.server_port}/releases"
            )
            yield s
        finally:
            s.shutdown()
            thread.join()


def manifest(slot):
    # DiskSlot keeps icons and quick actions out of the legacy current field.
    return slot["current"] | {k: v for k, v in slot.get("navigation", {}).items() if v}


def cli(args, s):
    with tempfile.TemporaryDirectory(prefix="dj-online-") as scratch:
        env = dict(os.environ, LOCALAPPDATA=scratch, APPDATA=scratch)
        root = Path(scratch) / "Doujiao2/profiles/market/native-v1"

        def call(*cmd, ok=True, core=args.core):
            r = subprocess.run(
                [core, "--profile", "market", "--batch", *cmd],
                env=env,
                cwd=core.parent,
                capture_output=True,
                timeout=90,
                creationflags=subprocess.CREATE_NO_WINDOW,
            )
            assert (r.returncode == 0) == ok, (
                cmd,
                r.returncode,
                r.stderr.decode("utf8", "replace"),
            )
            return r.stdout

        def installed():
            return json.loads(call("--list"))

        call("--self-test")
        call("--init")
        assert not installed() and not list(args.core.parent.rglob("*.djn"))
        assert json.loads((root / "apps.json").read_bytes()) == {}
        seed = json.loads(call("--list-online"))
        assert len(seed["plugins"]) == 16
        assert not (root / "plugin-center/catalog.v1").exists()
        call("--sync-plugins")
        assert json.loads(call("--list-online")) == seed
        for s.mode in ["signature", "offline"]:
            call("--sync-plugins", ok=False)
            assert json.loads(call("--list-online")) == seed
        s.mode = ""
        call("--install-online", "not-listed", ok=False)
        call("--install-online", "settings")
        assert set(installed()) == {"settings"}
        call("--disable", "settings", ok=False)
        call("--uninstall", "settings", ok=False)
        call("--check-ui", "settings")
        print(
            "OK empty payload / signed catalog / redirects / cache / protected settings",
            flush=True,
        )
        pid = "dev-toys"
        if args.older:
            call("--install", args.older)
            call("--disable", pid)
        before = installed()
        for s.mode in ["tamper", "cut", "bad-range"]:
            s.attempts.clear()
            call("--install-online", pid, ok=False)
            assert installed() == before
            assert len(s.attempts) == (3 if s.mode == "cut" else 1), (
                s.mode,
                s.attempts,
            )
        s.mode = "flaky"
        s.attempts.clear()
        s.ranges.clear()
        call("--install-online", pid)
        assert len(s.attempts) == 3 and len(s.ranges) >= 1 and s.ranges[-1][1] > 0
        print(
            "OK 503 then interrupted read, automatic resume, no retries on tamper/bad-range",
            flush=True,
        )
        s.mode = ""
        assert not list((root / "plugin-center").glob("*.part"))
        call("--install-online", pid, ok=False)
        if args.older:
            assert not installed()[pid]["enabled"]
            call("--rollback", pid)
            assert installed()[pid]["current"] == before[pid]["current"]
            call("--enable", pid)
        call("--uninstall", pid)
        call("--init")
        assert set(installed()) == {"settings"}
        s.mode = "cut"
        call("--install-online", pid, ok=False)
        s.mode = "restart"
        call("--install-online", pid)
        call("--verify")
        print(
            "OK damaged ZIP / resume 206 / bad range / restart 200 / reinstall / rollback",
            flush=True,
        )
        s.mode = "offline"
        if args.full:
            call("--init", core=args.full)
            assert set(installed()) == {"settings", pid}
            call("--init")
            assert set(installed()) == {"settings", pid}
            call("--uninstall", pid)
            call(
                "--install", next((args.full.parent / "plugins").glob("dev-toys-*.djn"))
            )
            call("--check-app", pid)
            print(
                "OK switch to offline edition and local install, choices preserved",
                flush=True,
            )
        s.mode = ""
        if args.all_plugins:
            for item in seed["plugins"]:
                plugin = item["app"]["id"]
                if plugin not in installed():
                    call("--install-online", plugin)
                assert manifest(installed()[plugin]) == item["app"]
                print("OK installed", plugin, flush=True)
            call("--verify")
            assert len(installed()) == 16
            print("PASS all 16 downloads and plugin self-checks", flush=True)


def desktop(args, s):
    def scenario(start, job, root, profile, win, core, samples):
        main = win()

        def visible(i):
            h = control(main, i)
            return bool(h and showing(h))

        def click(i):
            wait(lambda: visible(i), f"visible action {i}", 5)
            expect(u.PostMessageW(main, 0x111, i, 0))
            time.sleep(0.22)

        def confirm(ok=True):
            wait(lambda: find("Doujiao2.Prompt", None), "confirm prompt", 6)
            h = find("Doujiao2.Prompt", None)
            expect(u.PostMessageW(h, 0x111, 272 if ok else 273, 0))
            wait(lambda: not find("Doujiao2.Prompt", None), "dismiss prompt")

        def snap(name):
            time.sleep(0.4)
            shot(main, name)

        def state():
            return set(json.loads((root / "native-v1/apps.json").read_bytes()))

        def partial():
            return max(
                (
                    p.stat().st_size
                    for p in (root / "native-v1/plugin-center").glob("*.part")
                ),
                default=0,
            )

        def pause(text):
            return visible(37) and title(control(main, 37)) == text

        try:
            wait(
                lambda: state() == {"settings"} and not visible(38),
                "automatic settings",
                25,
            )
            snap("market")
            expect(u.PostMessageW(main, 0x111, 25, 0))

            def panel():
                return find("Doujiao2.Rail", "快捷启动")

            wait(lambda: panel() and showing(panel()), "plugin search")
            edit = control(panel(), 101)
            type_in(edit, "时光相册")
            time.sleep(0.2)
            shot(panel(), "search")
            expect(u.PostMessageW(edit, 0x100, 13, 1))
            confirm(False)
            assert state() == {"settings"}
            assert visible(1009) and visible(1019)
            click(1009)
            click(1019)
            snap("selected")
            click(36)
            confirm(False)
            assert state() == {"settings"} and visible(36)
            s.ranges.clear()
            s.mode = "slow"
            click(36)
            confirm()
            wait(lambda: partial() > 2200000, "transfer progress")
            snap("progress")
            click(37)
            wait(lambda: pause("继续"), "pause button")
            snap("paused")
            saved = partial()
            time.sleep(0.45)
            assert saved and saved == partial()
            s.mode = ""
            click(37)
            wait(
                lambda: (
                    state() == {"settings", "file-workspace", "knowledge-base"}
                    and not visible(38)
                ),
                "batch installation",
                40,
            )
            assert any(offset == saved for _, offset in s.ranges), s.ranges
            snap("complete")
            s.mode = "skip"
            s.attempts.clear()
            click(1029)
            click(1039)
            click(36)
            confirm()
            wait(
                lambda: pause("重试") and "dev-toys" in state(),
                "skip failed item and continue batch",
                40,
            )
            assert "markdown-editor" not in state()
            assert len([x for x in s.attempts if x.startswith("markdown-editor-")]) == 3
            assert title(control(main, 1022)) == "重新下载"
            snap("retry")
            click(39)
            wait(lambda: find("Doujiao2.Prompt", None), "download manager")
            prompt = find("Doujiao2.Prompt", None)
            assert title(control(prompt, 272)) == "重试失败项"
            shot(prompt, "retry-dialog")
            confirm(False)
            click(1022)
            wait(lambda: pause("重试"), "row retry", 25)
            assert len([x for x in s.attempts if x.startswith("markdown-editor-")]) == 6
            s.mode = ""
            click(39)
            confirm()
            wait(
                lambda: "markdown-editor" in state() and not visible(38),
                "dialog retry success",
            )
            print("OK queue continued, row retry and retry dialog", flush=True)
            click(33)
            snap("installed")
            click(30)
            s.mode = "slow"
            for _ in range(5):
                if visible(1052):
                    break
                expect(u.PostMessageW(main, 0x111, 18, 0))
                time.sleep(0.22)
            click(1052)
            confirm()
            wait(lambda: partial() > 200000, "in progress")
            click(38)
            wait(lambda: not visible(38), "cancel")
            assert "video-downloader" not in state() and partial() == 0
            s.mode = "offline"
            click(35)
            wait(lambda: not visible(38), "sync failure")
            snap("offline")
            expect(u.MoveWindow(main, 0, 0, 960, 560, True))
            snap("narrow")
            for _ in range(6):
                if visible(1052):
                    break
                expect(u.PostMessageW(main, 0x111, 18, 0))
                time.sleep(0.22)
            snap("narrow-scroll")
            assert visible(1052) and len(state()) == 5
            assert root.name == profile and profile.startswith("perf-")
            spec = dict(
                version=1,
                base="dark",
                density="relaxed",
                font_size=16,
                radius=8,
                colors={},
            )
            (root / "theme.json").write_text(
                json.dumps(dict(active=spec, saved=[])), encoding="utf8"
            )
            time.sleep(1.4)
            snap("dark")
            assert capture(main).convert("L").getpixel((12, 10)) < 130
            print(
                "OK first run, batch, pause, continue, retry, cancel, installed filter, cached offline, narrow window",
                flush=True,
            )
        except Exception:
            snap("failure")
            print(
                "state", state(), "partial", partial(), "ranges", s.ranges, flush=True
            )
            raise

    def before(start, job, root, profile, win, core, screens):
        assert len(json.loads((root / "native-v1/apps.json").read_bytes())) == 16
        time.sleep(0.8)
        shot(win(), "before")

    def first_offline(start, job, root, profile, win, core, screens):
        main = win()
        wait(
            lambda: title(control(main, 37)) == "重试" if control(main, 37) else False,
            "first run offline",
        )
        assert json.loads((root / "native-v1/apps.json").read_bytes()) == {}
        shot(main, "initial-offline")
        s.mode = ""
        expect(u.PostMessageW(main, 0x111, 37, 0))
        wait(
            lambda: (
                set(json.loads((root / "native-v1/apps.json").read_bytes()))
                == {"settings"}
                and not showing(control(main, 38))
            ),
            "retry automatic setup",
        )
        print("OK first run offline and automatic settings recovery", flush=True)

    if args.baseline:
        demo(
            args.baseline.resolve(strict=True), [], args.screens, before, ("--center",)
        )
    s.mode = "offline"
    demo(args.core, [], args.screens, first_offline, ("--center",))
    s.mode = ""
    demo(args.core, [], args.screens, scenario, ("--center",))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("core", type=Path)
    p.add_argument("assets", type=Path)
    p.add_argument("--full", type=Path)
    p.add_argument("--baseline", type=Path)
    p.add_argument("--older", type=Path)
    p.add_argument("--screens", type=Path)
    p.add_argument("--ui-only", action="store_true")
    p.add_argument("--all-plugins", action="store_true")
    args = p.parse_args()
    args.core = args.core.resolve(strict=True)
    if args.full:
        args.full = args.full.resolve(strict=True)
    if args.older:
        args.older = args.older.resolve(strict=True)
    with mirror(args.assets.resolve(strict=True)) as s:
        if not args.ui_only:
            cli(args, s)
        if args.screens:
            args.screens.mkdir(parents=True, exist_ok=True)
            sys.argv = [__file__, str(args.core), "--screens", str(args.screens)]
            desktop(args, s)


if __name__ == "__main__":
    main()
