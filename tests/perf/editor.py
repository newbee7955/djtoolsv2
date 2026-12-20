"""Edit only generated files in a disposable profile, through the signed GPUI window."""

import sys
import time
from pathlib import Path

from run import demo, u, wait, waitproc
from tabs import box, children, ping, point, shot, showing, title, type_in


def exercise(start, job, root, profile, win, core, samples):
    def active(name):
        return next(
            (h for text, h in children(win()).items() if name in text and showing(h)),
            None,
        )

    def ready(name):
        wait(lambda: active(name), "missing window " + name, 45)
        view = active(name)
        ping(view)
        assert u.GetDpiForWindow(view) == 96
        time.sleep(1.5)
        shot(view, name)
        return view

    workspace = ready("文件工作区")
    if samples:
        package = samples / "markdown-editor-2.7.1.djn"
        process = start("--upgrade", str(package))
        assert waitproc(process.hp, 60_000) == 0
        assert ready("文件工作区") == workspace
    point(workspace, 342, 174)
    view = ready("Markdown")
    assert ("2.7.1" in title(view)) == bool(samples)
    width, _ = box(view)
    doc = root / "documents" / "文档 000.md"
    original = doc.read_bytes()

    def save(label, test):
        time.sleep(0.55)
        shot(view, label)
        point(view, width - 46, 33)

        def committed():
            try:
                return test(doc.read_bytes())
            except PermissionError:
                return False

        wait(committed, label + " on disk", 12)
        time.sleep(0.65)
        assert committed()
        print(label, "disk contents PASS", flush=True)

    point(view, 105, 195)
    type_in(view, "X")
    save(
        "typed",
        lambda data: data.count(b"X") == 1 and data.replace(b"X", b"") == original,
    )
    typed = doc.read_bytes()
    start("--open", "file-workspace")
    assert ready("文件工作区") == workspace
    start("--open", "markdown-editor")
    assert ready("Markdown") == view
    point(view, 41, 117)
    save("undo", lambda data: data == original)
    point(view, 87, 117)
    save("redo", lambda data: data == typed)
    point(view, width - 439, 33)
    time.sleep(0.7)
    shot(view, "instant")
    type_in(view, "Y")
    save(
        "inline",
        lambda data: data.count(b"Y") == 1 and data.replace(b"Y", b"") == typed,
    )
    inline = doc.read_bytes()
    point(view, 41, 117)
    save("undo-inline", lambda data: data == typed)
    point(view, 87, 117)
    save("redo-inline", lambda data: data == inline)


if __name__ == "__main__":
    Path(sys.argv[3]).mkdir(parents=True, exist_ok=True)
    demo(
        Path(sys.argv[1]).resolve(strict=True),
        [],
        Path(sys.argv[4]).resolve(strict=True) if len(sys.argv) > 4 else None,
        exercise,
        ("--open", "file-workspace"),
    )
