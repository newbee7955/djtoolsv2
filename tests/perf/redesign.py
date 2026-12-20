"""Native center filters, themed settings and the S3 browser on an isolated desktop.

python -B tests/perf/redesign.py path/to/dj-core.exe --screens build/redesign
Requires Windows, 96 DPI, Pillow and the 16 installed plugins.
"""

import argparse
import ctypes as c
import json
import os
import sys
import threading
import time
from pathlib import Path
from typing import ClassVar

from center14 import inspect_menu
from lists14 import protect
from run import B, H, demo, expect, fn, u, w, wait
from tabs import (
    box,
    capture,
    children,
    control,
    parent,
    ping,
    point,
    showing,
    title,
    type_in,
)

sys.path.insert(
    0, str(Path(__file__).resolve().parents[2] / "plugins/object-storage/service")
)
import mock_s3


class Bucket(mock_s3.S3):
    requests: ClassVar[list] = []

    def verify(self, path, blob):
        query = super().verify(path, blob)
        self.requests.append((self.command, path.path, query.get("prefix")))
        return query


def seed(root, port):
    config = {
        "id": 1,
        "name": "本机测试",
        "provider": "MinIO",
        "endpoint": f"127.0.0.1:{port}",
        "region": "us-east-1",
        "bucket": "sample",
        "path_style": True,
        "tls": False,
        "cdn": "",
    }
    auth = {"access": "fixture-access", "secret": "fixture-secret"}
    book = {"accounts": [{"profile": config, "auth": auth}], "active": 1, "last_id": 1}
    protect(root / "object-storage.dat", book)


def exercise(start, job, root, profile, win, core, screens):
    assert profile.startswith("perf-")
    assert root == Path(os.environ["LOCALAPPDATA"]) / "Doujiao2" / "profiles" / profile
    seed(root, server.server_port)
    main = win()
    assert u.GetDpiForWindow(main) == 96
    apps = json.loads((root / "native-v1/apps.json").read_bytes())
    ids = sorted(apps, key=lambda k: apps[k]["current"]["order"])
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)

    def viewport(width=1420, height=920):
        expect(resize(main, 0, 0, 0, width, height, 0x14))
        time.sleep(0.55)

    def cmd(i):
        expect(u.PostMessageW(main, 0x111, i, 0))

    def row(name, action=1):
        return 1000 + ids.index(name) * 10 + action

    def show(name):
        cmd(row(name))

        def active():
            return next(
                (
                    h
                    for caption, h in children(main).items()
                    if apps[name]["current"]["title"] in caption
                    and parent(h) == main
                    and showing(h)
                ),
                None,
            )

        wait(active, name, 40)
        h = active()
        ping(h)
        time.sleep(1.4)
        return h

    def snap(h, name):
        time.sleep(0.5)
        ping(h)
        image = capture(h)
        assert image.size == box(h)
        image.save(screens / (name + ".png"))
        print(name, image.size, flush=True)
        return image

    def click(h, x, y):
        point(h, x, y)
        expect(u.PostMessageW(h, 0x200, 0, (4 << 16) | 4))
        time.sleep(0.35)

    def menu_visible(name):
        return showing(control(main, row(name, 7)))

    def filter_by(i):
        expect(u.PostMessageW(control(main, i), 0xF5, 0, 0))
        time.sleep(0.4)

    viewport()
    assert title(control(main, 30)) == f"全部 {len(ids)}"
    snap(main, "center")
    actions = inspect_menu(main, row("settings", 7), "settings-actions")
    assert 8 in actions and 3 not in actions and 5 not in actions
    actions = inspect_menu(main, row("dev-toys", 7), "plugin-actions", select=3)
    assert 5 in actions
    wait(lambda: title(control(main, 32)) == "已停用 1", "disable via menu", 7)
    filter_by(32)
    assert [app for app in ids if menu_visible(app)] == ["dev-toys"]
    enable = control(main, row("dev-toys", 3))
    assert showing(enable) and title(enable) == "启用"
    snap(main, "disabled")
    expect(u.PostMessageW(enable, 0xF5, 0, 0))
    wait(lambda: title(control(main, 32)) == "已停用 0", "enable in filter", 7)
    assert not any(menu_visible(app) for app in ids)
    snap(main, "disabled-empty")
    filter_by(30)

    settings = show("settings")
    click(settings, 100, 151)
    assert snap(settings, "theme").getpixel((942, 250)) == (24, 119, 166)
    storage = show("object-storage")
    snap(storage, "storage")
    assert not Bucket.requests, (
        "selecting a saved connection must not contact the server"
    )
    click(storage, 100, 106)
    wait(lambda: ("GET", "/sample/", "") in Bucket.requests, "connect to bucket", 10)
    time.sleep(0.45)
    table = snap(storage, "contents")

    def ink(image, x, y):
        return (
            image.crop((x - 9, y - 3, x + 9, y + 3)).convert("L").getextrema()[0] < 165
        )

    # The column for row menus stays aligned for a folder, short and long names.
    for y in (167, 213, 259, 305):
        assert ink(table, 1150, y), ("missing row menu", y)
    click(storage, 1150, 213)
    snap(storage, "popup")
    assert ("GET", "/sample/hello.txt", None) not in Bucket.requests
    click(storage, 1055, 247)
    wait(lambda: ("GET", "/sample/hello.txt", None) in Bucket.requests, "text preview")
    snap(storage, "preview")

    click(storage, 1135, 135)
    time.sleep(0.5)
    click(storage, 258, 213)
    selected = snap(storage, "selected")
    assert ink(selected, 1150, 213), "selection should not shift the list"
    assert selected.getpixel((612, 213)) != table.getpixel((612, 213))
    click(storage, 258, 213)

    # Grid columns fill the same bounds, without loading any thumbnails implicitly.
    click(storage, 1090, 119)
    grid = snap(storage, "grid")
    assert all(ink(grid, x, 270) for x in (518, 834, 1150))
    click(storage, 952, 119)

    click(storage, 335, 167)
    wait(lambda: ("GET", "/sample/", "folder/") in Bucket.requests, "open folder")
    snap(storage, "folder")
    requests = len(Bucket.requests)
    click(storage, 285, 68)
    wait(
        lambda: ("GET", "/sample/", "") in Bucket.requests[requests:], "root breadcrumb"
    )
    time.sleep(0.6)

    # The create field receives focus directly, Enter creates only a synthetic marker.
    click(storage, 1075, 68)
    type_in(storage, "new-folder")
    snap(storage, "new-folder")
    for msg in (0x100, 0x101):
        expect(u.PostMessageW(storage, msg, 13, 1))
    wait(lambda: "new-folder/" in mock_s3.objects, "create via Enter", 6)
    snap(storage, "created")
    assert mock_s3.objects["hello.txt"] == b"hello\nworld\r\n"
    assert all(method != "DELETE" for method, _, _ in Bucket.requests)

    cmd(11)
    wait(lambda: showing(control(main, 31)), "return to center")
    filter_by(31)
    wait(
        lambda: menu_visible("settings") and menu_visible("object-storage"),
        "running filter",
    )
    assert not menu_visible("dev-toys")
    snap(main, "running")
    viewport(960, 620)
    snap(main, "running-small")
    assert show("settings") == settings
    snap(settings, "theme-small")
    assert show("object-storage") == storage
    snap(storage, "storage-small")
    click(storage, 50, 26)
    snap(storage, "tree-small")
    click(storage, 694, 26)
    assert snap(storage, "tree-back").getpixel((680, 63)) == (20, 120, 85)
    print(
        "Menu protection, filters, signed loopback S3 and narrow panes PASS", flush=True
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    args = parser.parse_args()
    screens = args.screens.resolve()
    screens.mkdir(exist_ok=True, parents=True)
    sys.argv[:] = [sys.argv[0], str(args.core), "--screens", str(screens)]
    mock_s3.objects.update({f"资料集-{i:03d}.txt": b"loopback" for i in range(10)})
    mock_s3.objects["项目笔记" * 18 + ".txt"] = b"long name"
    with mock_s3.HTTPServer(("127.0.0.1", 0), Bucket) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            demo(args.core.resolve(strict=True), [], screens, exercise, ("--center",))
        finally:
            server.shutdown()
