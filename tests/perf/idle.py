"""Compare real sandbox actions before and after two views become inactive."""

import json
import os
import sys
import time
from pathlib import Path
from run import demo, wait, u, expect
from paired import capture, until_pixel, ACTIVE, BUTTON, sample
from tabs import box, children, control, showing, send, title, ping, point, shot


def events(root):
    result = []
    for path in root.glob("timing-*.tsv"):
        for row in path.read_text(encoding="ascii").splitlines():
            if row.count("\t") == 2:
                end, stage, us = row.split("\t")
                if us.isdecimal():
                    result.append((int(end), stage, int(us)))
    return sorted(result)


def idle(start, job, root, profile, win, core, options):
    main = win()
    after = core.parent.name.endswith("Preview9")
    assert u.GetDpiForWindow(main) == 96
    wait(
        lambda: (
            showing(main)
            and showing(control(main, 11))
            and send(control(main, 100), 0x18B, 0, 0) == 8
        ),
        "sidebar",
        60,
    )
    ping(main)
    time.sleep(0.6)
    bar = control(main, 100)
    record = {"version": core.parent.name, "views": {}}
    options.append(record)
    rows = sorted(
        json.loads((root / "native-v1/apps.json").read_bytes()).values(),
        key=lambda r: r["current"]["order"],
    )

    def tab(name, label):
        index = next(i for i, r in enumerate(rows) if r["current"]["id"] == name)

        def handle():
            return next(
                (
                    h
                    for text, h in children(main).items()
                    if label in text and showing(h) and label in title(main)
                ),
                None,
            )

        print("select", name, flush=True)
        t = time.perf_counter()
        assert send(bar, 0x186, index, 0) == index
        expect(u.PostMessageW(main, 0x111, 100 | (1 << 16), bar))
        wait(handle, "tab " + name, 60)
        h = handle()
        ping(h)
        ms = (time.perf_counter() - t) * 1000
        time.sleep(0.55)
        if name not in record["views"]:
            record["views"][name] = round(ms, 3)
        return h

    def checked(view):
        with capture(view) as color:
            until_pixel(color, 24, 69, ACTIVE)
            # An empty file yields the label 未发现常见结构问题, not just
            # a button hover. Wait for its glyph at 96 DPI in both versions.
            assert color(62, 134) != 0x717563
            t = time.perf_counter()
            pos = (77 << 16) | 240
            for key, flag in [(0x200, 0), (0x201, 1), (0x202, 0)]:
                expect(u.PostMessageW(view, key, flag, pos))
            expect(u.PostMessageW(view, 0x200, 0, (420 << 16) | 660))
            until_pixel(color, 62, 134, 0x717563)
            until_pixel(color, 235, 69, ACTIVE)
            return round((time.perf_counter() - t) * 1000, 3)

    def run_tool(view):
        def successes():
            log = root / "events.log"
            return (
                log.read_text(encoding="utf8").count("event=run result=ok")
                if log.is_file()
                else 0
            )

        previous = successes()
        point(view, box(view)[0] - 80, 38)
        wait(lambda: successes() > previous, "JSON example", 30)
        time.sleep(0.35)

    md = tab("markdown-editor", "Markdown 编辑器")
    with capture(md) as color:
        until_pixel(color, 24, 110, BUTTON)
    if after:
        assert not any(stage == "worker_start" for _, stage, _ in events(root))
    point(md, 42, 115)
    with capture(md) as color:
        until_pixel(color, 24, 69, ACTIVE)
    if after:
        assert any(stage == "worker_start" for _, stage, _ in events(root))
    time.sleep(0.3)
    record["first_check_ms"] = checked(md)
    print("first document check", record["first_check_ms"], flush=True)
    time.sleep(0.3)
    shot(md, "document-check")
    point(md, 38, 77)
    tools = tab("dev-toys", "开发者工具")
    run_tool(tools)
    tab("settings", "应用设置")
    record["before"] = sample(job)
    time.sleep(14)
    record["after"] = sample(job)
    print("idle", record["before"], record["after"], flush=True)
    if after:
        released = sum(stage == "idle_worker_release" for _, stage, _ in events(root))
        assert released == 2, released
        assert record["after"]["processes"] < record["before"]["processes"]
    assert tab("markdown-editor", "Markdown 编辑器") == md
    record["second_check_ms"] = checked(md)
    assert tab("dev-toys", "开发者工具") == tools
    run_tool(tools)
    shot(tools, "json-resume")
    print("document check and JSON after idle PASS", flush=True)
    tab("knowledge-base", "知识库")
    tab("file-workspace", "文件工作区")
    time.sleep(1.2)
    if after:
        times = events(root)
        record["events"] = [
            {"offset_us": end - times[0][0], "stage": s, "elapsed_us": d}
            for end, s, d in times
        ]
        assert {s for _, s, _ in times} >= {
            "shell_present",
            "runtime",
            "services",
            "initial_state",
            "renderer_spawn",
            "gpui_init",
            "gpui_view",
            "window_attach",
            "view_check_load",
            "worker_start",
            "background_dispatch",
        }
    print("all views checked", flush=True)


if __name__ == "__main__":
    out = Path(sys.argv[2])
    Path(sys.argv[3]).mkdir(parents=True, exist_ok=True)
    os.environ["DJ_BENCH_TIMING"] = "1"
    results = []
    demo(Path(sys.argv[1]).resolve(), [], results, idle, ())
    with out.open("x", encoding="utf8") as report:
        json.dump(results[0], report, ensure_ascii=False, indent=2)
        report.write("\n")
