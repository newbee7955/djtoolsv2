"""Exercise a signed album plugin with synthetic video in a private desktop."""

import argparse
import ctypes as c
import json
import shutil
import sqlite3
import subprocess
import sys
import time
from contextlib import closing
from pathlib import Path

from album import near, seed
from media282 import fixture_media
from PIL import Image, ImageChops, ImageOps, ImageStat
from run import B, H, P, demo, expect, fn, k, u, w, wait, waitproc
from tabs import capture, children, parent, ping, point, shot, showing, type_in


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert profile.startswith("perf-") and u.GetDpiForWindow(main) == 96
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1420, 870, 0x14))
    if args.upgrade:
        proc = start("--upgrade", str(args.upgrade.resolve(strict=True)))
        assert waitproc(proc.hp, 60000) == 0
        exit_code = w.DWORD()
        expect(fn(k, "GetExitCodeProcess", B, H, P)(proc.hp, c.byref(exit_code)))
        assert exit_code.value == 0, ("upgrade", exit_code.value)
        current = json.loads((root / "native-v1/apps.json").read_bytes())["time-album"][
            "current"
        ]
        assert args.upgrade.stem == "time-album-" + current["version"], current[
            "version"
        ]
        print("upgraded", current["version"], flush=True)
        expect(u.PostMessageW(main, 0x111, 7, 0))
        time.sleep(0.7)
    path = seed(root, single=True)
    fixture_media(root, profile, args.media)
    clip = root.parents[2] / "album-samples" / "01.mp4"
    switch = 4 if args.extract else 440
    count = switch // 2 + 1
    frames = root / "time-album/vframes/1"
    frames.mkdir(parents=True)

    def ff(*options):
        subprocess.run(
            [str(args.media.resolve()), "-v", "error", "-nostdin", *options],
            check=True,
            timeout=30,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )

    size = "160x90"
    graph = "[0:v][1:v]concat=n=2:v=1:a=0"
    tail = ["-f", "lavfi", "-i", "color=c=blue:r=4:s=160x90:d=2"]
    if args.assets:
        models = root / "album-models"
        models.mkdir(exist_ok=True)
        shutil.copyfile(args.assets / "visual.litertlm", models / "visual.litertlm")
        cat = args.assets / "samples/chelsea.png"
        size = "450x300"
        graph = "[1:v]scale=450:300,format=yuv420p,setsar=1[tail];[0:v][tail]concat=n=2:v=1:a=0"
        tail = ["-loop", "1", "-framerate", "4", "-t", "2", "-i", str(cat)]

    ff(
        "-f",
        "lavfi",
        "-i",
        f"color=c=red:r=4:s={size}:d={switch}",
        *tail,
        "-filter_complex",
        graph,
        "-g",
        "4",
        "-c:v",
        "mpeg4",
        str(clip),
    )
    with closing(sqlite3.connect(path)) as db:
        db.execute(
            "INSERT INTO video_sources(id,source_id,title,file_path,status,frame_count,indexed_frames,duration_secs) VALUES(1,'demo','01.mp4',?,?,?,?,?)",
            (
                str(clip),
                "ready" if args.extract else "indexed",
                0 if args.extract else count,
                0 if args.extract else count,
                switch + 2,
            ),
        )
        if args.extract:
            # No frame from an earlier, longer version should survive a new extraction.
            ff(
                "-f",
                "lavfi",
                "-i",
                "color=green:s=160x90",
                "-frames:v",
                "1",
                str(frames / "f_00999.jpg"),
            )
        else:
            ff("-i", str(clip), "-vf", "fps=0.5", str(frames / "f_%05d.jpg"))
            for i in range(count):
                db.execute(
                    "INSERT INTO video_frames(video_id,timestamp_secs,thumb_rel,caption) VALUES(1,?,?,?)",
                    (
                        i * 2,
                        f"vframes/1/f_{i + 1:05}.jpg",
                        "蓝 · 天空/风景" if i * 2 == switch else "红 · 暖色/生活",
                    ),
                )
        if args.assets:
            db.execute(
                "INSERT OR REPLACE INTO album_kv(key,value) VALUES('ai_consent_enabled','1')"
            )
        db.commit()

    def pane():
        return next(
            (
                h
                for label, h in children(main).items()
                if "时光相册" in label and showing(h) and parent(h) == main
            ),
            None,
        )

    start("--open", "time-album")
    wait(pane, "album", 32)
    h = pane()

    def snapshot(name, delay=0.65):
        time.sleep(delay)
        ping(h)
        shot(h, name)

    green = (19, 119, 85)

    def ready():
        im = capture(h)
        return (
            im is not None
            and near(im, 1108, 20, green, 16)
            and near(im, 32, 445, (32, 32, 180), 15)
        )

    wait(ready, "album timeline ready", 35)
    snapshot("home")
    point(h, 704, 26)
    wait(lambda: near(capture(h), 1039, 98, green, 16), "video tab", 8)
    snapshot("video")
    if args.extract:
        point(h, 988, 144)

        def indexed():
            with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
                return db.execute(
                    "select status,indexed_frames from video_sources"
                ).fetchone() == ("indexed", count)

        wait(indexed, "fresh extraction", 30)
        snapshot("indexed", 1.75)
    offset = 43 if args.extract else 0
    point(h, 170, 223 + offset)
    type_in(h, "一只猫" if args.assets else "蓝色")
    snapshot("query", 0.25)
    if args.extract:
        for message, event in ((0x100, 0x1C0001), (0x101, 0xC01C0001)):
            expect(u.PostMessageW(h, message, 13, event))
            time.sleep(0.12)
    else:
        point(h, 1100, 223)
    snapshot("results", 7.0 if args.baseline else 1.6)

    if args.assets:
        # The neutral filename, generated tag and OCR must not give the answer away.
        with Image.open(cat) as pic:
            target = pic.convert("RGB")

        def matched(box):
            frame = capture(h)
            if frame is None:
                return False
            got = frame.crop(box).convert("RGB")
            ref = ImageOps.fit(target, got.size)
            diff = ImageChops.difference(got.resize((14, 14)), ref.resize((14, 14)))
            return sum(ImageStat.Stat(diff).mean) / 3 < 20

        def complete():
            with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
                return (
                    db.execute("select count(*) from video_frame_vectors").fetchone()[0]
                    == count
                )

        try:
            wait(complete, "semantic video indexing", 90)
            with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
                assert db.execute(
                    "select count(*) from video_frames where caption like '%猫%' or ocr_text like '%猫%'"
                ).fetchone() == (0,)
            wait(
                lambda: matched((39, 435, 213, 545)), "cat as first semantic result", 24
            )
        finally:
            snapshot("results", 0.35)
        point(h, 110, 490)
        try:
            wait(lambda: matched((328, 427, 868, 747)), "cat in video player", 20)
        finally:
            snapshot("playback", 0.12)
        print("PASS semantic match and playback at 4s without any textual hint")
        return

    def blue_y():
        im = capture(h)
        return next(
            (y for y in range(300, 695, 8) if near(im, 110, y, (0, 0, 255), 14)), 0
        )

    if args.baseline:
        assert not blue_y()
        print("baseline: no match for blue at 440s")
        return
    wait(blue_y, "blue frame in results", 20)
    snapshot("results", 0.25)
    point(h, 110, blue_y() + 34)
    snapshot("open", 0.35)
    try:
        wait(
            lambda: near(capture(h), 571, 594, (0, 0, 255), 14),
            "playback at the matching frame",
            16,
        )
    finally:
        snapshot("playback", 0.1)
    print(f"PASS blue frame at {switch}s, playback at matched time")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("core", type=Path)
    parser.add_argument("--media", type=Path, required=True)
    parser.add_argument("--screens", type=Path, required=True)
    parser.add_argument("--extract", action="store_true")
    parser.add_argument(
        "--assets", type=Path, help="Public album_r4 assets for semantic video search"
    )
    edition = parser.add_mutually_exclusive_group()
    edition.add_argument("--upgrade", type=Path)
    edition.add_argument("--baseline", action="store_true")
    args = parser.parse_args()
    args.extract |= args.assets is not None
    if args.baseline and args.extract:
        parser.error("--baseline requires the long video fixture")
    args.screens.mkdir(parents=True, exist_ok=False)
    sys.argv[:] = [
        sys.argv[0],
        str(args.core),
        "--screens",
        str(args.screens.resolve()),
    ]
    demo(args.core.resolve(), [], args.screens.resolve(), scenario, ("--center",))
