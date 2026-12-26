"""Exercise a knowledge upgrade, rollback and re-upgrade on a private desktop.

python -B tests/perf/knowledge_upgrade.py OLD/dj-core.exe NEW/dj-core.exe
Use --from-version for the source and --to-version to replay a prior target.
Both hosts need their signed offline bundles. Use run.demo's disposable Job,
profile and desktop. Only the plugin writes the knowledge database.
"""

import argparse
import ctypes as c
import json
import os
import sqlite3
import time
from contextlib import closing
from pathlib import Path

from run import B, DWORD, H, P, demo, expect, find, fn, k, u, wait, waitproc
from tabs import children, pid, ping, point, showing, studio_idle

APP = "knowledge-base"
NEW = "2.11.4"


def scenario(start, job, root, profile, win, previous, current):
    scratch = Path(os.environ["LOCALAPPDATA"]).resolve()
    assert root.resolve() == scratch / "Doujiao2" / "profiles" / profile
    assert profile.startswith("perf-") and Path(os.environ["APPDATA"]).parent == scratch
    host = previous

    def call(*args):
        proc = start(*args, application=host)
        assert waitproc(proc.hp, 110000) == 0, args
        code = DWORD()
        expect(fn(k, "GetExitCodeProcess", B, H, P)(proc.hp, c.byref(code)))
        assert code.value == 0, (args, code.value)

    def version(expected):
        slots = json.loads((root / "native-v1/apps.json").read_bytes())
        assert slots[APP]["current"]["version"] == expected, slots[APP]
        call("--verify")
        print("Verified", APP, expected, flush=True)

    def query(sql):
        (path,) = root.rglob("knowledge.sqlite3")
        with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
            return db.execute(sql).fetchall()

    def records():
        return query(
            """SELECT e.id, e.head, e.review, e.published, r.body
               FROM entries e JOIN revisions r ON e.id=r.id AND e.head=r.version
               ORDER BY e.id"""
        )

    def logs():
        return query(
            "SELECT entry,version,state,done,undo FROM capture_log ORDER BY id"
        )

    saved = {}
    history = []

    def revisions():
        return query("SELECT id,version,body FROM revisions ORDER BY id,version")

    def capture(label):
        source = scratch / f"验收-{label}.md"
        # Exact duplicates are filtered before the confirmation card. Change
        # the same source to prove the plugin loads and advances its old head.
        number = saved[label][1] + 1 if label in saved else 1
        body = f"# Synthetic {label}\n测试资料 {label} / {profile}。版本 {number}"
        source.write_text(body, encoding="utf8")
        assert source.read_text(encoding="utf8") == body
        call("--open", APP, "--kb-ingest=" + str(source))

        def card():
            h = find(None, "豆角 · 确认收录")
            if (
                h
                and showing(h)
                and any(
                    "知识库" in name and showing(v) and pid(v) == pid(h)
                    for name, v in children(win()).items()
                )
            ):
                return h

        wait(card, "missing knowledge capture card", 45)
        h = card()
        pane = next(
            v
            for name, v in children(win()).items()
            if "知识库" in name and showing(v) and pid(v) == pid(h)
        )
        time.sleep(0.9)
        ping(h)
        assert records() == sorted(saved.values()), (
            "records changed before confirmation"
        )
        assert revisions() == sorted(history)
        before = logs()
        point(h, 112, 126)
        wait(lambda: len(logs()) > len(before), "missing capture log")
        wait(lambda: not card(), "capture card did not close")
        # The transaction can be visible before the records view finishes
        # refreshing. A busy window refuses a rollback or a manager exit.
        if not studio_idle(pane):
            print("Waiting for knowledge view after commit", label, number, flush=True)
            wait(lambda: studio_idle(pane), "knowledge view still processing", 20)
        after = logs()
        assert after[:-1] == before
        entry, revision, state, done, undo = after[-1]
        assert done and entry and "失败" not in state, after[-1]
        rows = records()
        assert undo and revision == number, after[-1]
        if label in saved:
            assert entry == saved[label][0], "source identity changed"
        (row,) = (item for item in rows if item[0] == entry)
        assert row[2:4] == (1, None) and body in row[4], row
        saved[label] = row
        history.append((entry, revision, row[4]))
        assert saved[label][:2] == (entry, revision)
        assert rows == sorted(saved.values())
        assert revisions() == sorted(history)
        print(label, entry, revision, state, flush=True)

    version(OLD)
    capture("old")
    # Close the old manager so the new plugin uses its matching host/runtime.
    expect(u.PostMessageW(win(), 0x111, 8, 0))
    wait(lambda: not win(), "old manager exit", 30)
    time.sleep(1)
    host = current
    package = str(current.parent / "plugins" / f"{APP}-{NEW}.djn")
    call("--upgrade", package)
    manager = start("--hidden", application=host)
    wait(win, "new manager", 45)
    version(NEW)
    capture("old")
    capture("new")
    call("--rollback", APP)
    version(OLD)
    capture("new")
    capture("old")
    call("--upgrade", package)
    version(NEW)
    capture("old")
    capture("new")
    assert query("PRAGMA integrity_check") == [("ok",)]
    assert query("PRAGMA foreign_key_check") == []
    expect(u.PostMessageW(win(), 0x111, 8, 0))
    assert waitproc(manager.hp, 30000) == 0, "new manager exit"
    # run.demo expects a live manager for its own shutdown check.
    start("--hidden", application=host)
    wait(win, "restart after re-upgrade", 45)
    version(NEW)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument(
        "--from-version",
        choices=["2.10.1", "2.11.0", "2.11.1", "2.11.2", "2.11.3"],
        default="2.10.1",
    )
    parser.add_argument(
        "--to-version", choices=["2.11.1", "2.11.2", "2.11.3", NEW], default=NEW
    )
    args = parser.parse_args()
    OLD = args.from_version
    NEW = args.to_version
    if OLD == NEW:
        parser.error("source and target versions must differ")
    for core, release in [(args.previous, OLD), (args.current, NEW)]:
        assert core.is_file() and core.name == "dj-core.exe"
        assert (core.parent / "plugins" / f"{APP}-{release}.djn").is_file()
    demo(args.previous.resolve(), [], args.current.resolve(), scenario)
    print("Knowledge upgrade, rollback and re-upgrade PASS")
