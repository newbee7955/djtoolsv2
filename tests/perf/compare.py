"""Render Markdown from paired measurements and releases."""

import json
import math
import sys
from pathlib import Path
from statistics import mean, median
from zipfile import ZipFile

APPS = {
    "knowledge-base": "知识库",
    "markdown-editor": "Markdown 编辑器",
    "settings": "应用设置",
    "file-workspace": "文件工作区",
    "dev-toys": "开发者工具",
}
MIGRATED = list(APPS)[:3]
MIB = 1024**2


def load_data(records, dist):
    versions = [records[0]["version"], records[1]["version"]]
    assert versions in (
        ["Doujiao2-Preview7", "Doujiao2-Preview8"],
        ["Doujiao2-Preview8", "Doujiao2-Preview9"],
    )
    assert len(records) % 2 == 0 and len(records) >= 2
    inputs = []
    for i in range(len(records) // 2):
        for j in range(2):
            r = records[2 * i + j]
            assert r["round"] == i + 1 and r["version"] == versions[(i + j) % 2]
            expected = [MIGRATED[(i + n) % 3] for n in range(3)]
            assert [item["plugin"] for item in r["opened"]] == expected
            for item in r["opened"]:
                inputs.append(len(item["actions_ms"]))
                assert min(item["actions_ms"]) > 0 and item["start_ms"] > 0
    assert len(set(inputs)) == 1
    for v in versions:
        zip_path = dist / (v + "-win-x64.zip")
        with ZipFile(zip_path) as z:
            sizes = {
                f.filename.removeprefix(v + "/"): f.file_size for f in z.infolist()
            }
        group = [r for r in records if r["version"] == v]
        sizes_by_id = {}
        for name in APPS:
            (sizes_by_id[name],) = [
                size
                for path, size in sizes.items()
                if path.startswith(f"plugins/{name}-") and path.endswith(".djn")
            ]
        extracted = sum(sizes.values())
        footprint = median(r["startup"]["installed_bytes"] for r in group)
        yield (
            group,
            {
                "完整 ZIP": zip_path.stat().st_size,
                "解压目录": extracted,
                "初始化新增配置目录": footprint,
                "解压目录和初始化数据合计": extracted + footprint,
                "宿主 dj-core.exe": sizes["dj-core.exe"],
                "公共运行时目录": sum(
                    s for p, s in sizes.items() if p.startswith("runtime/")
                ),
                "迁移的三个插件合计": sum(sizes_by_id[a] for a in MIGRATED),
                **{APPS[a] + " .djn": sizes_by_id[a] for a in APPS},
            },
        )


def compare(records, dist):
    (left, size7), (right, size8) = load_data(records, dist)
    lines = []

    def table(name):
        lines.extend(
            [
                "",
                f"## {name}",
                "",
                "| 指标 | Preview 7 | Preview 8 | 变化 |",
                "| --- | ---: | ---: | ---: |",
            ]
        )

    def row(name, a, b):
        change = f"{(b / a - 1) * 100:+.1f}%" if a else "—"
        if abs(b - a) < 1e-9:
            change = "持平"
        elif a and abs(b / a - 1) < 0.0005:
            change = "增幅小于 0.05%" if b > a else "降幅小于 0.05%"
        lines.append(f"| {name} | {a:.2f} | {b:.2f} | {change} |")

    def summary(name, key):
        row(name, *(median(key(r) for r in group) for group in (left, right)))

    def entries(group, plugin):
        return [item for r in group for item in r["opened"] if item["plugin"] == plugin]

    table("磁盘占用（MiB）")
    for key in size7:
        row(key, size7[key] / MIB, size8[key] / MIB)
    table("启动耗时中位数（毫秒）")
    summary("新目录初始化", lambda r: r["startup"]["init_ms"])
    summary("已初始化的主窗口", lambda r: r["startup"]["main_ms"])
    extra = "background_ms" in left[0]["startup"]
    if extra:
        assert all(len(r["switch_ms"]) == 12 for r in records)
        summary("主窗口与两项后台服务响应", lambda r: r["startup"]["background_ms"])
    for plugin in MIGRATED:
        row(
            APPS[plugin] + "首次显示",
            *(median(i["start_ms"] for i in entries(g, plugin)) for g in (left, right)),
        )

    if extra:
        row(
            "点击新建笔记到写作界面",
            *(
                median(i["new_ms"] for i in entries(g, "markdown-editor"))
                for g in (left, right)
            ),
        )
        row(
            "每轮编辑器打开与新建耗时之和",
            *(
                median(
                    i["new_ms"] + i["start_ms"] for i in entries(g, "markdown-editor")
                )
                for g in (left, right)
            ),
        )

    lines.extend(
        [
            "",
            "## 启动波动（毫秒）",
            "",
            "| 项目 | Preview 7 最小至最大 | Preview 8 最小至最大 | 前版均值 | 本版均值 | 本版用时更短的轮数 |",
            "| --- | ---: | ---: | ---: | ---: | ---: |",
        ]
    )
    for metric, title in [
        ("init_ms", "新目录初始化"),
        ("main_ms", "主窗口"),
        *([("background_ms", "含两项后台响应")] if extra else []),
        *((app, APPS[app]) for app in MIGRATED),
    ]:
        a, b = (
            [item["start_ms"] for item in entries(group, metric)]
            if metric in MIGRATED
            else [r["startup"][metric] for r in group]
            for group in (left, right)
        )
        lines.append(
            f"| {title} | {min(a):.2f} 至 {max(a):.2f} | {min(b):.2f} 至 {max(b):.2f} | {mean(a):.2f} | {mean(b):.2f} | {sum(y < x for x, y in zip(a, b))}/{len(a)} |"
        )

    table("整个进程组的内存和进程数中位数")
    for phase, title in (("idle", "仅主窗口"), ("all", "三个插件都打开")):
        for key, label in (
            ("private_mib", "私有提交量 MiB"),
            ("ws_mib", "工作集合计 MiB"),
            ("processes", "进程数"),
        ):
            summary(f"{title} · {label}", lambda r: r[phase][key])

    if extra:
        table("已打开标签间切换（毫秒）")
        switches = [[x for r in g for x in r["switch_ms"]] for g in (left, right)]
        row("主窗口切换 P50", *(median(s) for s in switches))
        row(
            "主窗口切换 P95",
            *(sorted(s)[math.ceil(0.95 * len(s)) - 1] for s in switches),
        )
    table("点击到选中态可见（毫秒）")
    for plugin in [*MIGRATED, None]:
        title = APPS[plugin] if plugin else "全部"
        samples = [
            [
                ms
                for r in group
                for item in r["opened"]
                if plugin is None or item["plugin"] == plugin
                for ms in item["actions_ms"]
            ]
            for group in (left, right)
        ]
        row(title + " P50", *(median(s) for s in samples))
        row(title + " P95", *(sorted(s)[math.ceil(0.95 * len(s)) - 1] for s in samples))
        if not plugin:
            row("全部最大值", *(max(s) for s in samples))
            lines += [
                "",
                f"每版共 {len(samples[0])} 次有效点击。耗时超过 50 毫秒的次数分别为 "
                + " 和 ".join(
                    f"{sum(x > 50 for x in s)}（{sum(x > 50 for x in s) / len(s):.1%}）"
                    for s in samples
                )
                + "。",
            ]
    probes = [
        median(item["read_ms"] for r in group for item in r["opened"])
        for group in (left, right)
    ]
    lines.append(
        f"每组截图读取时间的中位数分别为 {probes[0]:.2f} 和 {probes[1]:.2f} 毫秒。"
    )
    rendered = "\n".join(lines)
    if left[0]["version"].endswith("Preview8"):
        return (
            rendered.replace("迁移的三个插件合计", "知识库、编辑器、设置合计")
            .replace("Preview 8", "Preview 9")
            .replace("Preview 7", "Preview 8")
        )
    return rendered


def compare_sidebar(records):
    """Five rotated navigation orders, in alternating release order."""
    sequence = [
        "knowledge-base",
        "file-workspace",
        "markdown-editor",
        "dev-toys",
        "settings",
    ]
    assert len(records) == 2 * len(sequence)
    groups = [[], []]
    for position, row in enumerate(records):
        n = position // 2
        version = (n + position) % 2
        assert row["round"] == n + 1
        assert row["version"] == f"Doujiao2-Preview{8 + version}"
        assert [item["plugin"] for item in row["opened"]] == sequence[n:] + sequence[:n]
        assert all(
            0 < item["handler_ms"] <= item["visible_ms"] for item in row["opened"]
        )
        groups[version].append(row)

    output = [
        "| 插件 | 前版通知返回 | 本版通知返回 | 前版首屏 | 本版首屏 | 首屏变化 | 本版首屏更快的轮数 |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for plugin in sequence:
        sets = [
            [
                next(item for item in row["opened"] if item["plugin"] == plugin)
                for row in group
            ]
            for group in groups
        ]
        a, b = (median(item["handler_ms"] for item in group) for group in sets)
        c, d = (median(item["visible_ms"] for item in group) for group in sets)
        wins = sum(new["visible_ms"] < old["visible_ms"] for old, new in zip(*sets))
        output.append(
            f"| {APPS[plugin]} | {a:.2f} | {b:.2f} | {c:.2f} | {d:.2f} | {(d / c - 1) * 100:+.1f}% | {wins}/5 |"
        )
    output.extend(
        [
            "",
            "| 全部五个页面首次打开后 | Preview 8 | Preview 9 |",
            "| --- | ---: | ---: |",
        ]
    )
    for key, label in (
        ("private_mib", "私有提交量 MiB"),
        ("ws_mib", "工作集合计 MiB"),
        ("processes", "进程数"),
    ):
        a, b = (median(r["all"][key] for r in group) for group in groups)
        output.append(f"| {label} | {a:.2f} | {b:.2f} |")
    return "\n".join(output)


def compare_probe(records):
    """Per-page maximum synchronous message latency during ten launches."""
    assert len(records) == 4
    groups = [{}, {}]
    for i, record in enumerate(records):
        v = (i + i // 2) % 2
        assert (
            record["version"] == f"Doujiao2-Preview{8 + v}"
            and record["round"] == i // 2 + 1
        )
        assert record["probe"] and len(record["opened"]) == 5
        assert {item["plugin"] for item in record["opened"]} == set(APPS)
        for item in record["opened"]:
            assert item["ping_ms"] and min(item["ping_ms"]) >= 0
            groups[v].setdefault(item["plugin"], []).append(max(item["ping_ms"]))
    rows = [
        "| 启动期间主窗口的最长消息等待（毫秒） | 前版第 1 轮 | 前版第 2 轮 | 本版第 1 轮 | 本版第 2 轮 |",
        "| --- | ---: | ---: | ---: | ---: |",
    ]
    for app, label in APPS.items():
        values = groups[0][app] + groups[1][app]
        rows.append(
            "| " + label + " | " + " | ".join(f"{v:.2f}" for v in values) + " |"
        )
    return "\n".join(rows)


if __name__ == "__main__":
    records = [
        json.loads(line)
        for line in Path(sys.argv[1]).read_text(encoding="utf8").splitlines()
    ]
    print(compare(records, Path(sys.argv[2])))
    if len(sys.argv) >= 4:
        sidebar = [
            json.loads(line)
            for line in Path(sys.argv[3]).read_text(encoding="utf8").splitlines()
        ]
        print(compare_sidebar(sidebar))
    if len(sys.argv) == 5:
        probe = [
            json.loads(line)
            for line in Path(sys.argv[4]).read_text(encoding="utf8").splitlines()
        ]
        print(compare_probe(probe))
