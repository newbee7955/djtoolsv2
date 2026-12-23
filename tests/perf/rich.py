"""Exercise the shell's argument and the global AI preferences on a disposable desktop."""

import sqlite3
import sys
import time
from contextlib import closing
from pathlib import Path

from paired import capture, until_pixel
from run import demo, expect, find, u, wait, waitproc
from tabs import capture as capture_frame
from tabs import children, pid, point, shot, showing, title

ACTIVE = 0xE7ECDE  # default selected surface, in GDI COLORREF order


def records_ink(frame):
    """96 DPI default layout, excluding navigation, counts and notifications."""

    def ink(bounds):
        return sum(frame.crop(bounds).convert("L").histogram()[:155])

    return (
        ink((300, 209, 500, 241)),  # first title
        ink((266, 247, 500, 274)),  # first excerpt
        ink((974, 211, 1045, 242)),  # pending badge
        ink((615, 432, 813, 466)),  # empty-state hint
    )


def wait_for_record(library):
    deadline = time.monotonic() + 6
    last = None
    while True:
        frame = capture_frame(library)
        if frame is not None:
            last = frame
            heading, excerpt, badge, hint = records_ink(frame)
            if heading > 80 and excerpt > 80 and badge > 30 and hint < 20:
                frame.save(Path(sys.argv[3]) / "captured.png")
                return
        if time.monotonic() >= deadline:
            assert last is not None, "could not capture the records list"
            last.save(Path(sys.argv[3]) / "captured.png")
            raise AssertionError(
                "committed capture did not appear in the active records list "
                f"(title, excerpt, pending badge, empty hint ink: {records_ink(last)})"
            )
        time.sleep(0.15)


def test_routes(start, job, root, profile, win, core, samples):
    main = win()

    def target(label):
        return next(
            (
                v
                for name, v in children(main).items()
                if label in name and showing(v) and label in title(main)
            ),
            None,
        )

    def open_plugin(name, label, *args):
        p = start("--open", name, *args)
        assert waitproc(p.hp, 40000) == 0
        wait(lambda: target(label), "no active " + label, 45)
        view = target(label)
        assert u.GetDpiForWindow(view) == 96
        time.sleep(1.5)
        return view

    source = root.parents[2] / "测试收录材料.md"
    source.write_text("# 临时验收文档\n蓝色标签用于本地验收。", encoding="utf8")
    library = open_plugin("knowledge-base", "知识库", "--kb-ingest=" + str(source))
    shot(library, "capture-layout")

    def confirm_card():
        card = find(None, "豆角 · 确认收录")
        return card if card and pid(card) == pid(library) and showing(card) else None

    wait(confirm_card, "missing independent capture card")
    card = confirm_card()
    time.sleep(0.7)
    shot(card, "capture")
    (database,) = root.rglob("knowledge.sqlite3")

    def entries():
        with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
            return db.execute(
                """SELECT l.path, e.review, e.published, r.body FROM capture_log l
                JOIN entries e ON e.id=l.entry AND e.head=l.version
                JOIN revisions r ON e.id=r.id AND e.head=r.version
                WHERE l.done=1"""
            ).fetchall()

    assert entries() == [], "capture preview committed without approval"
    before = capture_frame(library)
    assert before is not None
    heading, excerpt, badge, hint = records_ink(before)
    assert max(heading, excerpt, badge) < 20 and hint > 100, (
        f"expected initial empty records list, got {records_ink(before)}"
    )
    point(card, 112, 126)
    wait(entries, "capture not committed")
    ((path, review, published, body),) = entries()
    assert Path(path).name == source.name and review == 1 and published is None
    assert "蓝色标签用于本地验收" in body
    print(
        "preview before capture / source and pending content checked PASS", flush=True
    )
    wait_for_record(library)
    print("active records list shows the pending capture PASS", flush=True)
    config = open_plugin("settings", "应用设置")
    shot(config, "settings-layout")
    # The current settings tree indents the AI service leaf under Models and tools.
    point(config, 64, 268)
    expect(u.PostMessageW(config, 0x200, 0, (420 << 16) | 660))
    time.sleep(1.2)
    with capture(config) as pixel:
        until_pixel(pixel, 148, 268, ACTIVE)
    shot(config, "models")
    assert open_plugin("knowledge-base", "知识库", "--ask") == library
    with capture(library) as pixel:
        until_pixel(pixel, 102, 18, ACTIVE)
    shot(library, "ask")
    assert source.read_text(encoding="utf8").endswith("本地验收。")
    print("shell / global settings / ask activate same library view PASS", flush=True)


if __name__ == "__main__":
    Path(sys.argv[3]).mkdir(parents=True, exist_ok=True)
    demo(Path(sys.argv[1]).resolve(), [], None, test_routes)
