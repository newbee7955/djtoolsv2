"""Generate an auditable comparison from memory14.py JSON files.

python tests/perf/report14.py --old build/base14a build/base14b --new build/new14a build/new14b --out tests/reports/memory14.md
"""

import argparse
import json
import math
import statistics
from pathlib import Path

median = statistics.median
APPS = {
    "dj-core.exe": "Win32 宿主",
    "dj-services.exe": "公共服务",
    "file-workspace": "文件工作区",
    "markdown-editor": "Markdown 编辑器",
    "knowledge-base": "知识库",
    "dev-toys": "开发者工具",
    "video-downloader": "视频下载器",
    "time-album": "时光相册",
    "samba-manager": "Samba",
    "remote-assist": "远程协助",
    "object-storage": "对象存储",
    "video-analyzer": "视频分析",
    "screen-recorder": "屏幕录制",
    "clipboard-history": "剪贴板历史",
    "lan-transfer": "局域网快传",
    "image-editor": "图片编辑器",
    "drop-shelf": "文件暂存岛",
    "settings": "应用设置",
    "others": "其余工作进程",
}
PHASES = {
    "idle": "仅插件中心",
    "album": "相册三轮滚动",
    "large": "三张大图",
    "album-return": "退出大图",
    "samba": "添加并连接共享",
    "grid": "共享缩略图与滚动",
    "list": "列表、搜索与断开",
    "open": "增开插件",
    "warm": "插件轮换",
    "rest": "静置 0 至 69 秒",
    "quiet": "静置 15 至 25 秒",
    "deep": "静置末 6 秒",
    "resume": "逐个恢复",
    "close": "关闭并重开录制",
}


def load(path):
    data = json.loads((path / "bench.json").read_text(encoding="utf8"))
    events = data["events"]
    timings = data["timings"]
    assert len(timings["resume"]) in (12, 16) and timings["reopen"]
    assert timings["warm"].keys() == timings["resume"].keys()
    assert all(len(m) == 3 for m in timings["warm"].values())
    assert all(len(m) == 1 for m in timings["resume"].values())
    assert set(timings["open"]) == set(timings["warm"]) - {"samba-manager"}
    deep = max(t for t, p, _ in events if p == "sleep") - 6
    rows = []
    last = {}
    for t, p, items in events:
        if p == "sleep" and t >= deep:
            p = "deep"
        values = {key: [0.0] * 4 for key in [None, *APPS]}
        for pid, v in items.items():
            owner = data["labels"].get(pid, v[0]).split("/")[0]
            if owner not in APPS:
                owner = "others"
            for key in (None, owner):
                rec = values[key]
                rec[0] += 1
                rec[1] += v[1]
                rec[2] += v[2]
                if pid in last:
                    rec[3] += max(0, v[3] - last[pid][3])
        rows.append((t, p, values))
        last = items
    assert len([1 for _, p, _ in rows if p == "deep"]) >= 6
    return data, rows


def stats(trial, phase=None, key=None):
    included = {"hidden", "quiet", "sleep", "deep"} if phase == "rest" else {phase}
    rows = [
        (t, values[key]) for t, p, values in trial[1] if phase is None or p in included
    ]
    assert len(rows) >= 2, (phase, key)
    samples = [r for _, r in rows]
    cpu = sum(row[3] for _, row in rows[1:]) / (rows[-1][0] - rows[0][0])
    return (
        [median(v[i] for v in samples) for i in range(3)]
        + [cpu]
        + [max(v[i] for v in samples) for i in range(3)]
    )


def p95(values):
    return sorted(values)[math.ceil(len(values) * 0.95) - 1]


def generate(args):
    pair = tuple([load(p) for p in paths] for paths in (args.old, args.new))
    assert len(pair[0]) == len(pair[1])
    n = len(pair[0])
    selected = pair[0][0][0]["timings"]["warm"]
    count = len(selected)
    cpus = pair[0][0][0]["cpus"]
    for runs, version in zip(pair, ("13.1", "14")):
        for data, _ in runs:
            assert data["version"].strip() == "2.0.0-preview." + version
            assert data["cpus"] == cpus
            assert list(data["timings"]["warm"]) == list(selected)
            assert set(selected) <= set(APPS)
    phases = dict(PHASES)
    phases["open"] = f"增开 {count - 2} 个插件"
    phases["warm"] = f"{count} 个插件轮换"
    lines = []

    def write(s=""):
        lines.append(s)

    def compare(get, precision=1):
        a, b = map(get, pair)
        return f"{a:.{precision}f} → {b:.{precision}f}"

    def metrics(phase=None, key=None):
        return [
            compare(
                lambda runs, i=i: median(stats(r, phase, key)[i] for r in runs),
                0 if i in (0, 4) else 1,
            )
            for i in range(7)
        ]

    def timing(event, key=None):
        def values(runs):
            return [
                v
                for data, _ in runs
                for name, items in data["timings"][event].items()
                if key is None or name == key
                for v in items
            ]

        return [compare(lambda runs, f=f: f(values(runs))) for f in (median, p95)]

    def table(header):
        write()
        write("| " + " | ".join(header) + " |")
        write("|" + "---|" * len(header))

    def line(*cells):
        write("| " + " | ".join(cells) + " |")

    revised = [
        data.get("packages", {}).get("time-album") == "2.9.1" for data, _ in pair[1]
    ]
    assert len(set(revised)) == 1
    if revised[0]:
        assert all(data["packages"]["samba-manager"] == "2.9.1" for data, _ in pair[1])
    edition = "14 R2" if revised[0] else "14"
    write(f"# Preview 13.1 与 Preview {edition} 同机实测")
    write()
    write(
        f"表内由左至右为 13.1 → {edition}。每版独立运行 {n} 次，每轮新建一个临时配置、隔离桌面及 Windows Job。仅统计这次 Job 的进程，不采集日常使用的豆角。"
    )
    write()
    write(f"## {count} 个插件一起打开")
    write()
    write(
        f"同机共有 {cpus} 个逻辑核。内存单位 MiB。稳定值取最后一个标签保持前台、其余标签隐藏约 63 至 69 秒时的采样中位数。峰值按全流程同一采样点汇总，表内再取各轮中位数。CPU 为每秒消耗的 CPU 毫秒，1000 代表占满一个逻辑核。"
    )
    table(
        [
            "对象",
            "进程数",
            "专用工作集",
            "私有提交",
            "稳定 CPU",
            "峰值进程数",
            "工作集峰值¹",
            "提交峰值¹",
        ]
    )
    for key, name in [(None, "整套"), *APPS.items()]:
        if key in selected or key in (None, "dj-core.exe", "dj-services.exe", "others"):
            line(name, *metrics("deep", key)[:4], *metrics(None, key)[4:])
    write()
    write(
        "¹ 指采样的专用工作集及私有提交峰值。插件行合并本插件的窗口和控制器。工作进程、短时编码器和控制台等单列归入整套。各行峰值并不一定同时出现。插件中心快照显示窗口与控制器的私有提交和整机归一化 CPU。"
    )
    write()
    write("## 不同使用阶段")
    table(
        [
            "阶段",
            "进程数",
            "专用工作集",
            "私有提交",
            "CPU 毫秒/秒",
            "峰值进程数",
            "工作集峰值",
            "提交峰值",
        ]
    )
    for phase, name in phases.items():
        line(name, *metrics(phase))
    write()
    write("### 媒体插件单独统计")
    table(
        [
            "对象",
            "阶段",
            "进程数",
            "专用工作集",
            "私有提交",
            "CPU 毫秒/秒",
            "峰值进程数",
            "工作集峰值",
            "提交峰值",
        ]
    )
    for key, labels in [
        ("time-album", ("album", "large", "album-return", "warm", "deep", "resume")),
        ("samba-manager", ("grid", "list", "warm", "deep", "resume")),
    ]:
        for phase in labels:
            line(APPS[key], phases[phase], *metrics(phase, key))

    write()
    write("### Windows 记录的媒体进程峰值")
    write()
    write(
        "每个进程向 Windows 查询历史最大工作集（含共享页）与提交峰值，先按进程取最大值，再取各轮中位数。单位 MiB。这两项可发现采样间隔内的短峰，不可与表中的专用工作集相加。"
    )
    table(["对象", "进程", "历史工作集峰值", "历史提交峰值"])

    def high_water(runs, label, index):
        return median(
            max(
                values[index]
                for _, _, group in data["events"]
                for pid, values in group.items()
                if data["labels"].get(pid, values[0]) == label
            )
            for data, _ in runs
        )

    for key in ("time-album", "samba-manager"):
        for suffix, role in (("ui", "窗口"), ("svc", "控制器")):
            label = f"{key}/{suffix}"
            line(
                APPS[key],
                role,
                *(
                    compare(lambda runs, i=i, tag=label: high_water(runs, tag, i))
                    for i in (4, 5)
                ),
            )
    write()
    write("## 可响应延迟")
    write()
    write(
        f"单位毫秒。每版汇总 {n * count * 3} 次热切换、{n * count} 次长时间隐藏后切换。每轮最后留在前台的设置页也计入随后轮换，每个目标切换前打开另一标签。各插件恢复样本仅 {n} 个，尾值仅作参考。"
    )
    table(["对象", "热切换 P50", "热切换 P95", "恢复 P50", "恢复 P95"])
    for key in [None, *pair[0][0][0]["timings"]["warm"]]:
        line(APPS.get(key, "全部插件"), *timing("warm", key), *timing("resume", key))
    table(["操作", "P50", "P95"])
    line(f"首次打开 {count - 1} 个插件", *timing("open"))
    line("关闭并重开录制", *timing("reopen"))
    write()
    write(
        "从投递打开指令到目标子窗口可见且响应 WM_NULL。每约 3 毫秒轮询一次。该指标不含完成所有图片解码的时间。Samba 通过测试程序单独启动，未纳入首次打开统计。P95 取合并样本的最近秩。"
    )
    write()
    write("## 各轮原始摘要")
    table(
        [
            "版本 / 轮次",
            "末段进程",
            "专用工作集",
            "私有提交",
            "静置全段 CPU",
            "热切换 P50",
            "热切换 P95",
            "恢复 P50",
            "恢复 P95",
            "采样数",
        ]
    )
    for version, trials in zip(("13.1", edition), pair):
        for index, r in enumerate(trials, 1):
            samples = stats(r, "deep")
            times = []
            for event in ("warm", "resume"):
                vs = [x for group in r[0]["timings"][event].values() for x in group]
                times.extend([median(vs), p95(vs)])
            line(
                f"{version} / {index}",
                str(int(samples[0])),
                *(f"{x:.1f}" for x in [*samples[1:3], stats(r, "rest")[3], *times]),
                str(len(r[1])),
            )
    write()
    write("## 复现方法与边界")
    write()
    write(
        "- 在同一台 Windows x64 机器上使用 96 DPI、1420 × 870 窗口和相同默认主题。按 tests/perf/memory14.py 的 APPS 顺序运行。每轮建立 72 张 1920 × 1280 合成图片，三轮滚动后逐张打开三幅大图并退出。使用本机回环模拟共享，验证图片和视频、滚到末尾、进入文件夹、切换视图、搜索及断开。静置阶段的 Samba 已断开。"
    )
    write(
        "- 脚本只枚举所属 Job。用 K32QueryWorkingSet 排除可共享页，按 Windows x64 的 4 KiB 页计算专用工作集。私有提交使用 PROCESS_MEMORY_COUNTERS_EX.PrivateUsage。采样间隔约 0.4 秒加采样开销，可能漏过短峰。CPU 取相邻样本中同一进程的内核和用户时间增量，短命进程可能未计入。内存不含 GPU 专有显存。"
    )
    write(
        "- 每轮记录在独立输出目录的 bench.json。运行 python -B tests/perf/memory14.py <解压目录>/dj-core.exe <新目录>。需 Pillow、已构建的本地 fixture13.exe 和 FFmpeg。用 tests/perf/report14.py --old <旧目录列表> --new <新目录列表> --out <报告文件> 汇总。"
    )
    write(
        "- 本地隔离桌面使用的图形环境和合成图片复杂度与用户日常环境可能不同。不同轮次受文件缓存、系统调度和本机其他任务影响，数毫秒的差距不能视为稳定收益。"
    )
    if count == 16:
        write(
            "- 在 memory14.py 的输出目录参数后加 --all。额外插入剪贴板历史、局域网快传、图片编辑器和文件暂存岛，再打开设置。使用 53 条合成剪贴板记录和 23 张图库样本。关闭剪贴板采集，未启动局域网共享、截图及传输。该组单独统计，不并入 12 插件主试验。"
        )
    args.out.write_text("\n".join(lines) + "\n", encoding="utf8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--old", nargs="+", type=Path, required=True)
    parser.add_argument("--new", nargs="+", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    generate(parser.parse_args())
