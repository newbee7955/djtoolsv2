"""Exercise the packaged client on an isolated desktop using a local test share."""

import argparse
import ctypes as c
import json
import subprocess
import sys
import time
from pathlib import Path

from PIL import Image
from run import B, H, demo, expect, fn, u, w, wait, waitproc
from tabs import children, parent, ping, point, shot, showing, type_in


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert u.GetDpiForWindow(main) == 96
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1420, 870, 0x14))
    if options.upgrade:
        assert (
            waitproc(
                start("--upgrade", str(options.upgrade.resolve(strict=True))).hp, 60000
            )
            == 0
        )
        expect(u.PostMessageW(main, 0x111, 7, 0))
        time.sleep(0.8)
    if options.media:
        state = json.loads((root / "native-v1/apps.json").read_bytes())
        version = state["samba-manager"]["current"]["version"]
        print("Samba version", version, flush=True)
        assert version in {
            "2.8.2",
            "2.9.0",
            "2.9.1",
            "2.9.2",
            "2.10.0",
            "2.10.1",
            "2.10.2",
            "2.10.3",
            "2.10.4",
            "2.11.0",
            "2.11.1",
            "2.11.2",
            "2.11.3",
            "2.11.4",
        }
        from media282 import fixture_media

        if options.slow:
            # Never resolve a machine FFmpeg during the native fallback test.
            import os

            os.environ["PATH"] = str(Path(os.environ["SystemRoot"]) / "System32")
        else:
            fixture_media(root, profile, options.media)
    start("--open", "samba-manager")

    def pane():
        return next(
            (
                h
                for name, h in children(main).items()
                if "Samba" in name and parent(h) == main and showing(h)
            ),
            None,
        )

    wait(pane, "Samba", 30)
    h = pane()

    def snap(name):
        time.sleep(0.55)
        ping(h)
        shot(h, name)

    snap("samba-initial")
    point(h, 200, 29)
    snap("samba-form")
    if not options.fixture:
        return
    cmd = [options.fixture.resolve(strict=True)]
    if options.media:
        cmd.append(options.media.resolve(strict=True))
        if options.slow:
            cmd.append("--slow")
    with subprocess.Popen(
        cmd,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        creationflags=subprocess.CREATE_NO_WINDOW,
        text=True,
    ) as server:
        try:
            port = int(server.stdout.readline())
            assert 1024 <= port <= 65535 and port != 445
            print("signed fixture ready on dynamic port", flush=True)

            def enter(x, y, text, clear=0):
                point(h, x, y)
                # GPUI applies focus while presenting the next frame. Posted
                # WM_CHAR events must not overtake it on a busy test desktop.
                ping(h)
                time.sleep(0.4)
                if clear:
                    expect(u.PostMessageW(h, 0x100, 35, 1))
                    expect(u.PostMessageW(h, 0x101, 35, 1))
                    for _ in range(clear):
                        expect(u.PostMessageW(h, 0x100, 8, 1))
                        expect(u.PostMessageW(h, 0x101, 8, 1))
                    time.sleep(0.2)
                type_in(h, text)
                ping(h)
                time.sleep(0.15)

            enter(137, 178, "127.0.0.1")
            enter(540, 178, str(port), 3)
            enter(105, 239, "share")
            enter(130, 299, "tester")
            enter(401, 299, " demo fixture ")
            snap("samba-draft")
            point(h, 80, 397)
            time.sleep(0.7)
            snap("samba-test")
            with Image.open(screens / "samba-test.png") as im:
                # The success banner is absent from the pre-test form.
                # Sample the middle of the report, away from the old
                # test button and its green hover border.
                r, g, b = im.getpixel((246, 390))[:3]
                assert g > r + 5 and g > b, "login did not succeed"
                ys = [
                    y
                    for y in range(425, 660)
                    if im.getpixel((494, y))[1] - im.getpixel((494, y))[0] > 55
                ]
            assert len(ys) > 8, "test report missing"
            point(h, 516, ys[len(ys) // 2])
            snap("samba-saved")
            point(h, 60, 80)
            time.sleep(1)
            snap("samba-browse")
            with Image.open(screens / "samba-browse.png") as im:
                # The saved profile status changes from grey to connected green.
                r, g, b = im.getpixel((25, 86))[:3]
                assert g > r + 55 and g > b + 15, "saved profile did not connect"
                r, g, b = im.getpixel((22, 67))[:3]
                assert g > r + 5 and g > b, "saved profile not selected"
                # A short directory must leave the toolbar at the top of the pane.
                toolbar = im.crop((250, 0, 500, 95))
                assert (
                    sum(n for n, p in toolbar.getcolors(24000) if max(p[:3]) < 140) > 50
                ), "browser toolbar missing from the top of the directory"
            print("Signed loopback UI test and saved login PASS", flush=True)
            if options.media:

                def count_colors(name):
                    with Image.open(screens / f"{name}.png") as image:
                        pixels = image.crop(
                            (250, 95, image.width, min(700, image.height))
                        )
                        counts = pixels.convert("RGB").getcolors(
                            pixels.width * pixels.height
                        )
                        return (
                            sum(
                                n
                                for n, (r, g, b) in counts
                                if r > 200 and g < 60 and b < 60
                            ),
                            sum(
                                n
                                for n, (r, g, b) in counts
                                if b > 200 and g < 60 and r < 60
                            ),
                            sum(
                                n
                                for n, (r, g, b) in counts
                                if r > 200 and g > 200 and b < 60
                            ),
                        )

                def colors(name, threshold):
                    for _ in range(16):
                        snap(name)
                        red, blue, yellow = count_colors(name)
                        if red >= threshold and blue >= threshold and not yellow:
                            print(name, red, blue, flush=True)
                            return
                    cache = list(root.rglob("samba-thumbs/*.jpg"))
                    raise AssertionError(
                        (name, red, blue, yellow, "cached", len(cache))
                    )

                if options.slow:

                    def escape():
                        expect(u.PostMessageW(h, 0x100, 27, 1))
                        expect(u.PostMessageW(h, 0x101, 27, 1))
                        time.sleep(0.35)

                    def dimmed(name):
                        with Image.open(screens / f"{name}.png") as image:
                            return max(image.getpixel((50, 450))[:3]) < 230

                    # Wait for the low-resolution tile before requesting the remote image.
                    for _ in range(24):
                        snap("slow-grid")
                        with Image.open(screens / "slow-grid.png") as image:
                            if image.getpixel((510, 169))[1] < 60:
                                break
                    else:
                        raise AssertionError("image thumbnail missing")
                    before = time.monotonic()
                    point(h, 510, 169)
                    snap("slow-preview")
                    elapsed = time.monotonic() - before
                    print("Preview sample", round(elapsed, 2), "s", flush=True)
                    assert elapsed < 2 and dimmed("slow-preview"), (
                        "preview must open before the last read"
                    )
                    escape()
                    snap("slow-closed")
                    assert not dimmed("slow-closed")
                    point(h, 510, 169)
                    time.sleep(5)
                    snap("slow-complete")
                    assert (
                        dimmed("slow-complete")
                        and count_colors("slow-complete")[0] > 225000
                    )
                    escape()
                    point(h, 911, 164)
                    snap("slow-error")
                    assert dimmed("slow-error")
                    escape()
                    snap("slow-clean")
                    assert not dimmed("slow-clean")
                    print(
                        "Slow image visible, Esc, reopen, completion and invalid image PASS",
                        flush=True,
                    )
                colors("samba-grid", 6000)

                # Verify scheduling follows the visible rows even when no
                # directory navigation, search, or explicit refresh occurs.
                def wheel(steps):
                    pt = w.POINT(570, 420)
                    expect(
                        fn(u, "ClientToScreen", B, H, c.POINTER(w.POINT))(
                            h, c.byref(pt)
                        )
                    )
                    expect(u.PostMessageW(h, 0x200, 0, (420 << 16) | 570))
                    delta = (120 if steps > 0 else -120) & 65535
                    for _ in range(abs(steps)):
                        expect(
                            u.PostMessageW(
                                h, 0x20A, delta << 16, (pt.y << 16) | (pt.x & 65535)
                            )
                        )
                        time.sleep(0.045)

                wheel(-48)
                for _ in range(12):
                    snap("samba-wheel")
                    red, blue, yellow = count_colors("samba-wheel")
                    if yellow >= 4000 and blue == 0:
                        break
                else:
                    raise AssertionError(("offscreen thumbnails", red, blue, yellow))
                wheel(48)
                colors("samba-top", 6000)
                # Folder remains first, followed by PNG, MP4 and a corrupt JPEG.
                point(h, 350, 162)
                snap("samba-empty")
                assert max(count_colors("samba-empty")) < 100
                point(h, 390, 20)
                colors("samba-return", 6000)
                point(h, 970, 65)
                colors("samba-list", 1000)
                assert count_colors("samba-list")[1] < 5000, "still in grid view"
                point(h, 1090, 21)
                time.sleep(0.4)
                ping(h)
                type_in(h, "z-last")
                snap("samba-search")
                red, blue, yellow = count_colors("samba-search")
                assert red < 100 and blue < 100 and yellow > 1000, (red, blue, yellow)
                if version in (
                    "2.9.2",
                    "2.10.0",
                    "2.10.1",
                    "2.10.2",
                    "2.10.3",
                    "2.10.4",
                ):

                    def esc():
                        for msg, flag in ((0x100, 1), (0x101, 0xC0000001)):
                            expect(u.PostMessageW(h, msg, 27, flag))
                        time.sleep(0.45)

                    def right_click():
                        for msg, flag in ((0x200, 0), (0x204, 2), (0x205, 0)):
                            expect(u.PostMessageW(h, msg, flag, (85 << 16) | 54))
                            time.sleep(0.06)

                    def changed(first, second, region):
                        from PIL import ImageChops

                        with (
                            Image.open(screens / (first + ".png")) as a,
                            Image.open(screens / (second + ".png")) as b,
                        ):
                            delta = ImageChops.difference(
                                a.crop(region).convert("RGB"),
                                b.crop(region).convert("RGB"),
                            ).convert("L")
                            return sum(delta.histogram()[15:])

                    right_click()
                    snap("samba-context")
                    assert (
                        changed("samba-search", "samba-context", (48, 94, 169, 176))
                        > 550
                    )
                    point(h, 103, 126)
                    snap("samba-edit")
                    assert (
                        changed("samba-search", "samba-edit", (310, 100, 810, 510))
                        > 3800
                    )
                    esc()
                    point(h, 211, 88)
                    snap("samba-delete-menu")
                    point(h, 149, 177)
                    snap("samba-delete-confirm")
                    assert (
                        changed(
                            "samba-search", "samba-delete-confirm", (310, 100, 810, 510)
                        )
                        > 3800
                    )
                    esc()
                    snap("samba-preserved")
                    assert count_colors("samba-preserved")[2] > 1000
                    point(h, 211, 88)
                    snap("samba-actions")
                    point(h, 145, 121)
                else:
                    point(h, 45, 128)
                snap("samba-disconnect")
                assert max(count_colors("samba-disconnect")) < 100
                print(
                    "Visible image + short video, folder, list, search beyond 40 and disconnect PASS",
                    flush=True,
                )
        finally:
            server.communicate("\n", timeout=8)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", type=Path, required=True)
    parser.add_argument("--fixture", type=Path)
    parser.add_argument("--upgrade", type=Path)
    parser.add_argument(
        "--media", type=Path, help="verified test ffmpeg.exe for synthetic PNG and MP4"
    )
    parser.add_argument(
        "--slow",
        action="store_true",
        help="slow PNG and H.264 with no configured FFmpeg",
    )
    options = parser.parse_args()
    if options.media and not options.fixture:
        parser.error("--media requires --fixture")
    options.screens.mkdir(exist_ok=True, parents=True)
    sys.argv[:] = [
        sys.argv[0],
        str(options.core),
        "--screens",
        str(options.screens.resolve()),
    ]
    demo(options.core.resolve(), [], options.screens.resolve(), scenario, ("--center",))
