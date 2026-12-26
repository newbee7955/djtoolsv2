"""Check Explorer directory intake on run.demo's disposable desktop at 96 DPI."""

import argparse
import ctypes as c
import json
import os
import sqlite3
import time
from contextlib import closing
from functools import partial
from pathlib import Path

from run import B, DWORD, H, P, demo, expect, find, fn, k, u, w, wait, waitproc
from tabs import capture, children, pid, point, showing

APP = "knowledge-base"


def scenario(start, job, root, profile, win, core, screens, *, case):
    scratch = Path(os.environ["LOCALAPPDATA"]).resolve()
    assert profile.startswith("perf-") and scratch.name.startswith("djbench-")
    assert root.resolve() == scratch / "Doujiao2" / "profiles" / profile
    main = win()
    assert u.GetDpiForWindow(main) == 96
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    expect(resize(main, 0, 0, 0, 1420, 870, 0x14))

    def call(*args):
        proc = start(*args)
        assert waitproc(proc.hp, 90000) == 0, args
        code = DWORD()
        expect(fn(k, "GetExitCodeProcess", B, H, P)(proc.hp, c.byref(code)))
        assert code.value == 0, (args, code.value)

    if args.upgrade:
        call("--upgrade", str(args.upgrade.resolve(strict=True)))
    slots = json.loads((root / "native-v1/apps.json").read_bytes())
    print(APP, slots[APP]["current"]["version"], flush=True)

    def view():
        return next(
            (h for n, h in children(main).items() if "知识库" in n and showing(h)), None
        )

    def card():
        h = find(None, "豆角 · 确认收录")
        return h if h and showing(h) else None

    def records():
        uri = (root / "knowledge.sqlite3").as_uri() + "?mode=ro"
        with closing(sqlite3.connect(uri, uri=True)) as db:
            return db.execute(
                """SELECT l.path,e.review,e.published,r.body FROM capture_log l
                JOIN entries e ON e.id=l.entry AND e.head=l.version
                JOIN revisions r ON r.id=e.id AND r.version=e.head WHERE l.done=1"""
            ).fetchall()

    def count_rows():
        uri = (root / "knowledge.sqlite3").as_uri() + "?mode=ro"
        with closing(sqlite3.connect(uri, uri=True)) as db:
            return db.execute("SELECT count(*) FROM entries").fetchone()[0]

    def ingest(*items):
        call("--open", APP, *("--kb-ingest=" + str(item) for item in items))

    def no_card():
        if popup := card():
            assert pid(popup) == pid(h)
            capture(popup).save(screens / "unexpected-card.png")
            raise AssertionError("directory produced per-file confirmation cards")

    def batch_ready():
        no_card()
        if view() != h or not showing(main):
            return False
        # The mouse can still be over 收录所选 when retrying the same row.
        with capture(h) as frame:
            return frame.getpixel((357, 12)) == (222, 236, 231) and frame.getpixel(
                (902, 285)
            ) in ((20, 120, 85), (34, 128, 95))

    def preview(name):
        try:
            wait(batch_ready, "missing directory checklist", 50)
            time.sleep(0.65)
            no_card()
        finally:
            capture(h).save(screens / (name + ".png"))

    def confirm_y():
        # Find the full-width "save link only" button. The category field
        # moves it vertically when the last queued item is removed.
        with capture(h) as frame:
            ys = [
                y
                for y in range(405, min(700, frame.height))
                if frame.getpixel((151, y))
                == frame.getpixel((1010, y))
                == (20, 120, 85)
            ]
            return (ys[0] + ys[-1]) // 2 if len(ys) > 20 else 0

    def checked(x, y):
        with capture(h) as frame:
            return any(
                frame.getpixel((x + offset, y - 5)) == (20, 120, 85)
                for offset in range(-6, 7)
            )

    def private_checked():
        return checked(995, 385)

    def second_checked():
        return checked(109, confirm_y() + 104)

    if case == "receipt":
        folder = scratch / "atomic"
        folder.mkdir()
        item = folder / "entry.md"
        item.write_text("transaction fixture", encoding="utf8")
        ingest(folder)
        wait(view, "knowledge window", 45)
        h = view()
        preview("before")
        # Let the failure receipt succeed. It acts as a barrier proving that
        # the controller actually attempted to save the document.
        with closing(sqlite3.connect(root / "knowledge.sqlite3")) as db:
            db.execute(
                """CREATE TRIGGER deny_success BEFORE INSERT ON capture_log
                WHEN NEW.done=1 BEGIN SELECT RAISE(ABORT, 'receipt unavailable'); END"""
            )
            db.commit()
            point(h, 937, 295)
            wait(
                lambda: db.execute(
                    "SELECT count(*) FROM capture_log WHERE done=0 AND entry IS NULL"
                ).fetchone()[0],
                "missing failure receipt",
            )
            assert count_rows() == 0 and not records()
            db.execute("DROP TRIGGER deny_success")
            db.commit()
        ingest(folder)
        wait(lambda: checked(109, 494), "missing fresh row after failed log")
        preview("retry")
        point(h, 937, 295)
        wait(lambda: len(records()) == 1, "retry did not save the item")
        assert count_rows() == 1 and Path(records()[0][0]) == item
        print("Failed log rolls back file, retry persists once PASS", flush=True)
        return

    if case in ("pause", "reselect", "incoming"):
        # An unsupported first row pauses the batch for a per-file decision.
        first = scratch / "first"
        first.mkdir()
        (first / "01.unknown").write_text("link only", encoding="utf8")
        if case != "incoming":
            (first / "02.md").write_text("must not be imported", encoding="utf8")
        ingest(first)
        wait(view, "knowledge window", 45)
        h = view()
        preview("before")
        if case == "incoming":
            point(h, 994, 385)  # private
            wait(private_checked, "private checkbox")
        point(h, 1045 if case == "incoming" else 937, 295)
        wait(confirm_y, "first row needs confirmation")
        capture(h).save(screens / "paused.png")
        if case == "pause":
            assert second_checked()
            point(h, 109, confirm_y() + 104)
            wait(lambda: not second_checked(), "second row was not deselected")
            capture(h).save(screens / "deselected.png")
        if case == "reselect":
            assert second_checked()
            point(h, 909, 295)  # 全不选
            wait(
                lambda: confirm_y() > 570 and not second_checked(),
                "clearing the checklist did not revoke the pending batch",
            )
            point(h, 966, 294)  # 全选, without a new batch confirmation
            wait(second_checked, "reselect second row")
            capture(h).save(screens / "reselected.png")
        later = scratch / "later.md"
        later.write_text("next item", encoding="utf8")
        if case == "incoming":
            ingest(later)
            # Give the incoming event time to reach the open window. A new
            # card or loss of the old decision is a failure even with no writes.
            until = time.monotonic() + 1.5
            while time.monotonic() < until:
                assert not card() and confirm_y() and private_checked()
                time.sleep(0.08)
        if case == "reselect":
            point(h, 585, confirm_y())  # explicitly save only the first link
            wait(lambda: not confirm_y() and bool(records()), "missing saved link")
        else:
            point(h, 585, confirm_y() - 37)  # skip first
        wait(lambda: not confirm_y(), "did not dismiss first row")
        if case != "incoming":
            ingest(later)
        wait(card, "queued request did not resume", 30)
        capture(h).save(screens / "resumed.png")
        if case == "reselect":
            assert count_rows() == 1 and [Path(r[0]) for r in records()] == [
                first / "01.unknown"
            ], records()
            print(
                "Reselecting after clear-all requires a fresh batch grant PASS",
                flush=True,
            )
            return
        assert count_rows() == 0 and not records(), records()
        print(case, "resumed without importing an unconfirmed row PASS", flush=True)
        return

    folder = scratch / "右键目录 测试"
    nested = folder / "子目录"
    nested.mkdir(parents=True)
    samples = {
        folder / "01 第一份.md": "合成目录资料一",
        folder / "02 第二份.md": "合成目录资料二",
        nested / "03 第三份.md": "合成目录资料三",
    }
    for path, body in samples.items():
        path.write_text(body, encoding="utf8")
    (folder / "04 重复.md").write_text("合成目录资料一", encoding="utf8")
    (folder / "05 空文件.md").touch()
    (folder / "06 跳过.key").write_text("excluded", encoding="utf8")
    ingest(folder)
    wait(view, "knowledge window", 45)
    h = view()
    preview("directory")
    assert not records() and count_rows() == 0
    print("Directory preview without writing or per-file popups PASS", flush=True)
    point(h, 937, 295)
    wait(lambda: card() or len(records()) >= len(samples), "missing batch rows", 40)
    time.sleep(0.8)
    no_card()
    capture(h).save(screens / "saved.png")
    saved = records()
    assert len(saved) == count_rows() == len(samples), saved
    assert {Path(row[0]) for row in saved} == set(samples), saved
    for source, review, published, body in saved:
        assert (review, published) == (1, None) and samples[Path(source)] in body
    print(
        "One click saved 3 pending entries including nested file, no duplicates PASS",
        flush=True,
    )

    only = scratch / "单文件目录" / "独立.md"
    only.parent.mkdir()
    only.write_text("单文件目录独立收录", encoding="utf8")
    call("--open", "settings")
    wait(lambda: not view(), "switch to settings")
    ingest(only.parent)
    preview("one-child")
    point(h, 858, 294)
    wait(lambda: not batch_ready(), "clear current preview")
    time.sleep(0.6)
    no_card()
    assert count_rows() == len(saved)
    print(
        "One-child directory activates checklist, clear leaves database unchanged PASS",
        flush=True,
    )
    another = scratch / "01 另一个.md"
    another.write_text("多选验证", encoding="utf8")
    ingest(only, another)
    preview("multiple")
    # The queue sorts paths. Leave the first checked and remove the second.
    point(h, 109, 542)
    time.sleep(0.6)
    capture(h).save(screens / "selection.png")
    point(h, 937, 295)
    wait(lambda: card() or len(records()) > len(saved), "save checked file")
    time.sleep(0.8)
    no_card()
    saved = records()
    assert {Path(row[0]) for row in saved} == set(samples) | {another}, saved
    assert len(saved) == count_rows() == len(samples) + 1
    print(
        "Multiple Explorer files share one checklist and respect deselection PASS",
        flush=True,
    )

    ingest(only)
    wait(card, "missing single-file card", 35)
    assert pid(card()) == pid(h)
    time.sleep(0.7)
    capture(card()).save(screens / "single.png")
    point(card(), 38, 125)
    wait(lambda: not card(), "dismiss single file")
    time.sleep(0.7)
    assert count_rows() == len(saved)
    only.write_text("跳过后修改的文件内容", encoding="utf8")
    ingest(only)
    wait(card, "missing confirmation after skipping the same file", 15)
    time.sleep(0.7)
    point(card(), 112, 126)

    def saved_revision():
        return not card() and any(
            Path(path) == only
            and review
            and not published
            and "跳过后修改的文件内容" in body
            for path, review, published, body in records()
        )

    try:
        wait(saved_revision, "missing confirmed revision")
    except RuntimeError as exc:
        raise AssertionError((count_rows(), len(records()))) from exc
    assert len(records()) == count_rows() == len(saved) + 1
    print("Single-file card, skip, retry and save pending PASS", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("core", type=Path)
    parser.add_argument("--screens", required=True, type=Path)
    parser.add_argument("--upgrade", type=Path)
    cases = ("directory", "pause", "reselect", "incoming", "receipt")
    parser.add_argument("--case", choices=("all", *cases), default="all")
    args = parser.parse_args()
    args.screens.mkdir(parents=True, exist_ok=True)
    for case in cases if args.case == "all" else [args.case]:
        dest = args.screens if case == "directory" else args.screens / case
        dest.mkdir(parents=True, exist_ok=True)
        demo(args.core.resolve(strict=True), [], dest, partial(scenario, case=case))
