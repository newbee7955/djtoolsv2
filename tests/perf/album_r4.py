"""A packaged album in a private desktop with public, non-user fixtures only."""

import argparse
import ctypes as c
import json
import shutil
import sqlite3
import sys
import time
from contextlib import closing
from pathlib import Path

from album import seed
from PIL import Image, ImageChops, ImageOps, ImageStat
from run import B, H, demo, expect, fn, memory, u, w, wait, waitproc
from tabs import capture, children, parent, ping, point, shot, showing, type_in

HERE = Path(__file__).resolve().parents[2]
FILES = [
    "coffee.png",
    "rocket.jpg",
    "chelsea.png",
    "astronaut.png",
    "obama.jpg",
    "obama2.jpg",
    "biden.jpg",
    "two_people.jpg",
]


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert profile.startswith("perf-") and u.GetDpiForWindow(main) == 96
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1420, 870, 0x14))
    if opts.upgrade:
        assert (
            waitproc(
                start("--upgrade", str(opts.upgrade.resolve(strict=True))).hp, 60000
            )
            == 0
        )
        expect(u.PostMessageW(main, 0x111, 7, 0))
        time.sleep(0.75)
    slots = json.loads((root / "native-v1/apps.json").read_bytes())
    print("album", slots["time-album"]["current"]["version"], flush=True)
    assert slots["time-album"]["current"]["version"] in (
        "2.9.3",
        "2.10.0",
        "2.10.1",
        "2.10.2",
        "2.10.3",
        "2.10.4",
    )
    if opts.upgrade:
        assert (
            opts.upgrade.stem
            == "time-album-" + slots["time-album"]["current"]["version"]
        )
    path = seed(root)
    samples = root.parents[2] / "album-samples"
    with closing(sqlite3.connect(path)) as db:
        db.execute("delete from photos")
        db.execute("update album_kv set value='1' where key='ai_consent_enabled'")
        for i, name in enumerate([] if opts.legacy else FILES):
            clean = f"{i + 1:02}" + Path(name).suffix
            f = Path(opts.assets) / "samples" / name
            shutil.copyfile(f, samples / clean)
            db.execute(
                "INSERT INTO photos(id,source_id,rel_key,file_name,size_bytes,taken_at,date_day) VALUES(?,'demo',?,?,?,?,?)",
                (
                    i + 1,
                    clean,
                    clean,
                    f.stat().st_size,
                    1690000000 + i,
                    "2025-04-22" if i != 2 else "2024-04-22",
                ),
            )
        db.commit()
    if opts.legacy:
        import struct

        groups, identities = (3072, 320) if opts.large else (320, 3)

        with closing(sqlite3.connect(path)) as db:
            db.execute("DELETE FROM photos")
            db.execute("INSERT INTO face_group_versions VALUES('demo',2)")
            for i in range(1, groups + 1):
                key = f"{i}.jpg"
                db.execute(
                    "INSERT INTO photos(id,source_id,rel_key,file_name,date_day,face_scanned) VALUES(?,'demo',?,?, '2022-05-13',1)",
                    (i, key, key),
                )
                v = [0.0] * 512
                v[i % identities] = 1.0
                v[511] = i / (80000 if opts.large else 8000)
                vector = struct.pack("<512f", *v)
                db.execute(
                    "INSERT INTO people(id,source_id,name,is_manual) VALUES(?,'demo',?,?)",
                    (i, "已确认" if i == 1 else f"人物 {i}", int(i == 1)),
                )
                db.execute(
                    "INSERT INTO faces(photo_id,source_id,person_id,x,y,w,h,embedding,is_manual) VALUES(?,'demo',?,.2,.2,.3,.35,?,?)",
                    (i, i, vector, int(i == 1)),
                )
            db.execute(
                "UPDATE people SET cover_photo_id=1,birthday='2008-05-01',is_family=1 WHERE id=1"
            )
            db.execute("UPDATE album_kv SET value='0' WHERE key='ai_consent_enabled'")
            db.commit()

        def legacy_rows(sql):
            with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
                return db.execute(sql).fetchall()

        tick = time.perf_counter()
        start("--open", "time-album")
        wait(
            lambda: legacy_rows("SELECT version FROM face_group_versions") == [(3,)],
            "automatic cache migration without visiting People",
            32,
        )
        elapsed = time.perf_counter() - tick
        assert legacy_rows("SELECT count(*) FROM people") == [(identities,)]
        assert legacy_rows(
            "SELECT name,birthday,cover_photo_id,is_manual,is_family FROM people WHERE id=1"
        ) == [("已确认", "2008-05-01", 1, 1, 1)]
        assert legacy_rows("SELECT count(*) FROM cluster_saved_people") == [(groups,)]
        assert legacy_rows(
            "SELECT count(*) FROM faces WHERE photo_id=1 AND person_id=1 AND is_manual=1"
        ) == [(1,)]
        assert legacy_rows(
            f"SELECT count(*) FROM faces WHERE person_id IS NULL OR (photo_id%{identities})!=(person_id%{identities})"
        ) == [(0,)]
        assert legacy_rows("SELECT count(*) FROM faces") == [(groups,)]
        assert legacy_rows("SELECT count(*) FROM cluster_backups") == [(1,)]
        print(
            f"automatic R3 cache, {groups} groups, {identities} distinct synthetic identities, manual person, exact snapshot PASS",
            round(elapsed, 3),
            memory(job),
            flush=True,
        )

        # The SQLite commit can precede the final UI event. Waiting for the
        # result banner prevents a tray quit during the active-job confirmation.
        def finished():
            for label, h in children(main).items():
                if "时光相册" not in label or not showing(h) or parent(h) != main:
                    continue
                ping(h)
                frame = capture(h)
                if frame is None:
                    continue

                def ink(left, right, frame=frame):
                    strip = frame.crop((left, 60, right, 90)).convert("RGB")
                    return sum(n for n, px in strip.getcolors(35000) if max(px) < 162)

                # A completed job has one dismiss button. A running job also has
                # pause/resume to its left. Older builds have no dismiss button.
                stable = slots["time-album"]["current"]["version"].startswith("2.10.")
                controls = ink(frame.width - 145, frame.width - 62)
                dismiss = ink(frame.width - 60, frame.width - 15)
                if (
                    ink(15, 352) > 50
                    and controls < 8
                    and (dismiss > 10 if stable else dismiss < 8)
                ):
                    frame.save(screens / "legacy-ready.png")
                    return True
                frame.save(screens / "legacy-wait.png")
            return False

        time.sleep(0.45)
        wait(finished, "migration result in UI", 15)
        return
    models = root / "album-models"
    models.mkdir(exist_ok=True)
    face_models = opts.face_models or opts.assets / "face"
    for name in ("det_500m.onnx", "w600k_mbf.onnx"):
        shutil.copyfile(face_models / name, models / name)
    shutil.copyfile(opts.assets / "visual.litertlm", models / "visual.litertlm")

    def rows(sql):
        with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
            return db.execute(sql).fetchall()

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
    wait(pane, "album", 28)
    h = pane()

    def snap(name, delay=0.5):
        time.sleep(delay)
        ping(h)
        shot(h, name)

    def click(x, y, delay=0.35):
        point(h, x, y)
        time.sleep(delay)

    snap("home", 1.5)
    print("idle", memory(job), flush=True)
    click(310, 28)
    snap("people-start")
    tick = time.perf_counter()
    click(74, 204)
    metrics = []
    while time.perf_counter() - tick < 30:
        metrics.append(memory(job))
        if rows("select count(*) from people")[0][0]:
            break
    print(
        "face",
        round(time.perf_counter() - tick, 3),
        "peak",
        max(m["private_mib"] for m in metrics),
        rows("select group_concat(photo_id) from faces group by person_id"),
        flush=True,
    )
    membership = rows(
        "SELECT person_id,photo_id FROM faces ORDER BY person_id,photo_id"
    )
    assert sorted(
        tuple(i for p, i in membership if p == pid)
        for pid in {p for p, _ in membership}
    ) == [(4,), (5, 6, 8), (7, 8)], membership
    snap("face-done", 1.5)
    click(365, 28)
    snap("discover-start")
    click(190, 334)
    type_in(h, "一只猫")
    snap("typed", 0.2)
    tick = time.perf_counter()
    click(1084, 333)
    samples = []
    while time.perf_counter() - tick < 42:
        count = rows("select count(*) from photo_vectors")[0][0]
        m = memory(job)
        samples.append(m)
        if count == 2 and not (screens / "partial.png").exists():
            snap("partial", 0.1)
        if count == 8:
            break
        if count == 0 and time.perf_counter() - tick > 14:
            break
    print(
        "indexed",
        count,
        round(time.perf_counter() - tick, 3),
        max(m["private_mib"] for m in samples),
        max(m["ws_mib"] for m in samples),
        flush=True,
    )
    snap("first", 1.5)
    for i, text in enumerate(("一杯咖啡", "火箭", "宇航员")):
        click(1145, 334)
        click(175, 334)
        type_in(h, text)
        click(1084, 333)
        snap("q" + str(i), 1.25)
    hot = memory(job)
    print("hot", hot, flush=True)
    assert count == 8
    assert rows(
        "select count(*), min(length(vector)), max(length(vector)) from photo_vectors"
    ) == [(8, 768, 768)]
    assert len(rows("select * from people")) == 3

    def signature(img):
        return img.convert("RGB").resize((14, 14))

    targets = []
    for name in FILES:
        with Image.open(opts.assets / "samples" / name) as pic:
            targets.append(signature(ImageOps.fit(pic, (152, 144))))
    for label, expected in [("first", 2), ("q0", 0), ("q1", 1), ("q2", 3)]:
        with Image.open(screens / f"{label}.png") as frame:
            thumb = signature(frame.crop((35, 466, 187, 610)))
        errors = [
            sum(ImageStat.Stat(ImageChops.difference(thumb, ref)).mean) / 3
            for ref in targets
        ]
        assert errors.index(min(errors)) == expected and min(errors) < 18, (
            label,
            errors,
        )
        print(
            label, "top result PASS", FILES[expected], round(min(errors), 2), flush=True
        )
    click(216, 407)
    snap("broad", 0.75)
    with Image.open(screens / "broad.png") as frame:
        assert sum(ImageStat.Stat(frame.crop((205, 473, 345, 604))).stddev) > 35
    click(1145, 334)
    click(930, 334)
    type_in(h, "2024")
    click(1084, 333)
    snap("year", 0.8)
    with Image.open(screens / "year.png") as frame:
        thumb = signature(frame.crop((35, 466, 187, 610)))
        assert (
            sum(ImageStat.Stat(ImageChops.difference(thumb, targets[2])).mean) / 3 < 18
        )
    print("year + expand low confidence PASS", flush=True)
    time.sleep(14)
    cold = memory(job)
    assert (
        cold["processes"] < hot["processes"]
        and cold["private_mib"] < hot["private_mib"] - 350
    )
    print("released", cold, flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("core", type=Path)
    p.add_argument("--legacy", action="store_true")
    p.add_argument("--large", action="store_true")
    p.add_argument("--upgrade", type=Path)
    p.add_argument("--assets", type=Path, default=HERE / "build/retrieval")
    p.add_argument(
        "--face-models", type=Path, help="ONNX folder, defaults to <assets>/face"
    )
    p.add_argument("--screens", type=Path, required=True)
    opts = p.parse_args()
    opts.legacy |= opts.large
    opts.screens.mkdir(parents=True, exist_ok=False)
    sys.argv[:] = [
        sys.argv[0],
        str(opts.core),
        "--screens",
        str(opts.screens.resolve()),
    ]
    demo(opts.core.resolve(), [], opts.screens.resolve(), scenario, ("--center",))
