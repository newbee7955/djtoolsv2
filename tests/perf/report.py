"""Summarize build artifacts and paired benchmark readings. No paths or file contents are recorded."""

from pathlib import Path
from zipfile import ZipFile
from statistics import median
from math import ceil
import sys
import json

root = Path(__file__).resolve().parents[2]
out = root / "tests/reports"
data = Path(sys.argv[1])
rows = [json.loads(line) for line in data.read_text(encoding="utf-8").splitlines()]


def summary(v, case):
    results = [
        r["open"][-1]
        for r in rows
        if r["version"] == v
        and (
            len(r["open"]) == 2
            if case == "both"
            else len(r["open"]) == 1 and r["open"][0]["plugin"] == case
        )
    ]
    assert len(results) == rounds
    samples = sorted(n / 1000 for result in results for n in result["samples_us"])
    assert len(samples) == rounds * 24 and min(samples) > 0

    def med(field):
        return median(p[field] for p in results)

    return [
        med("start_ms"),
        min(p["start_ms"] for p in results),
        max(p["start_ms"] for p in results),
        med("processes"),
        med("private_mib"),
        med("ws_mib"),
        median(samples),
        samples[ceil(len(samples) * 0.95) - 1],
        sum(n > 33.33 for n in samples),
    ]


def item(v):
    path = root / f"dist/Doujiao2-Preview{v}-win-x64.zip"
    with ZipFile(path) as z:
        sizes = {}
        for name in ("dev-toys", "file-workspace", "dj-core.exe", "runtime/"):
            found = [e for e in z.infolist() if "/" + name in e.filename]
            sizes[name] = sum(e.file_size for e in found)
        sizes["pair"] = sizes["dev-toys"] + sizes["file-workspace"] + sizes["runtime/"]
        sizes["total"] = sum(e.file_size for e in z.infolist())
        sizes["zip"] = path.stat().st_size
    return sizes


versions = ["perf5", "perf6"]
rounds = len(set(r["round"] for r in rows))
assert len(rows) == 6 * rounds
assert all(
    {r["version"] for r in rows if r["round"] == i} == set(versions)
    for i in range(1, rounds + 1)
)
for group in versions:
    for i in range(1, rounds + 1):
        assert sorted(
            [
                tuple(p["plugin"] for p in r["open"])
                for r in rows
                if r["version"] == group and r["round"] == i
            ]
        ) == [("dev-toys",), ("file-workspace",), ("file-workspace", "dev-toys")]
for r in rows:
    assert r["idle"]["processes"] == 1
    for p in r["open"]:
        assert p["start_ms"] > 0 and p["private_mib"] > 0 and len(p["samples_us"]) == 24
a, b = item(5), item(6)
s = [
    "# 豆角 Preview 6 共享原生运行时实测",
    "",
    "## 文件大小",
    "",
    "| 内容 | Preview 5 | Preview 6 | 变化 |",
    "| --- | ---: | ---: | ---: |",
]
for key, title in [
    ("dj-core.exe", "宿主"),
    ("file-workspace", "文件工作区"),
    ("dev-toys", "开发者工具"),
    ("runtime/", "共享渲染器和签名"),
    ("pair", "两插件合计，含共享运行时"),
    ("total", "完整解压目录"),
    ("zip", "完整 ZIP"),
]:

    def fmt(n):
        if not n:
            return "—"
        return (
            f"{n / 1024:.0f} KiB" if key == "dj-core.exe" else f"{n / 1048576:.2f} MiB"
        )

    delta = f"{(b[key] / a[key] - 1) * 100:+.1f}%" if a[key] else "新增"
    s.append(f"| {title} | {fmt(a[key])} | {fmt(b[key])} | {delta} |")
s += [
    "",
    "按交付 ZIP 清单统计，插件大小含各自的计算模块，完整包包含另外三个原生插件。首行的宿主不含运行时。安装后每个配置另有已安装的插件程序、计算模块缓存与用户数据。",
    "",
    "## 启动与内存",
    "",
    "| 场景 | 版本 | 启动中位数 | 启动最短–最长 | 进程数 | 私有提交量 | 工作集之和 |",
    "| --- | --- | ---: | ---: | ---: | ---: | ---: |",
]
for v in versions:
    idle = [r["idle"] for r in rows if r["version"] == v]
    p0 = median(q["private_mib"] for q in idle)
    w0 = median(q["ws_mib"] for q in idle)
    s.append(f"| 仅宿主 | Preview {v[-1]} | — | — | 1 | {p0:.1f} MiB | {w0:.1f} MiB |")
inter = []
for case, title in [
    ("file-workspace", "文件工作区"),
    ("dev-toys", "开发者工具"),
    ("both", "同时打开两个窗口"),
]:
    for v in versions:
        t, fastest, slowest, count, p, w, m, h, j = summary(v, case)
        start = "—" if case == "both" else f"{t:.0f} ms"
        bounds = "—" if case == "both" else f"{fastest:.0f}–{slowest:.0f} ms"
        s.append(
            f"| {title} | Preview {v[-1]} | {start} | {bounds} | {count} | {p:.1f} MiB | {w:.1f} MiB |"
        )
        if case != "both":
            inter.append(
                f"| {title} | Preview {v[-1]} | {m:.2f} ms | {h:.2f} ms | {j} / {rounds * 24} |"
            )
s += [
    "",
    "## 界面操作耗时",
    "",
    "| 操作所在窗口 | 版本 | 中位数 | P95 | 超过 33.33 ms |",
    "| --- | --- | ---: | ---: | ---: |",
    *inter,
    "",
    "双开时另行记录了第二个窗口的切换命令耗时，文件工作区保持打开。",
    "",
    "| 场景 | 版本 | 中位数 | P95 | 超过 33.33 ms |",
    "| --- | --- | ---: | ---: | ---: |",
]
for v in versions:
    *_, m, h, j = summary(v, "both")
    s.append(
        f"| 双开切换命令 | Preview {v[-1]} | {m:.2f} ms | {h:.2f} ms | {j} / {rounds * 24} |"
    )
s += [
    "",
    "## 测试条件",
    "",
    f"- 同一台 Windows x64 电脑，Intel Core i5-14400，32 GB 内存。每版每种场景 {rounds} 轮，按轮次交替先后顺序。只装本次两个插件，在独立测试桌面内使用临时配置，另外三个插件的后台进程不参与计量。",
    "- 使用相同优化设置的 Release 构建，两个版本加入相同的 GPUI 计时回调。正式 ZIP 不包含计时入口。计时从已安装状态下发出打开命令开始，到窗口业务数据就绪并渲染后的下一帧回调。每次使用新的配置，含程序验签和必要的首次沙箱初始化。宿主预先运行，不含初次解压或安装插件时间。未清空系统磁盘缓存。",
    "- 在原生窗口直接调用实际操作处理器，每轮在含 120 个文件的工作区刷新 24 次，或在前两个开发者命令间切换 24 次。延迟截至操作结果对应的下一帧回调。每种场景独立汇总，P95 为从短到长排序后覆盖 95% 样本的耗时上限。指标不包含物理显示、鼠标或键盘延迟，不能用于推算滚动帧率。",
    "- 统计当前测试作业内的宿主、控制器、窗口和沙箱进程。每次操作序列完成后取 3 次内存读数的中位数，再按轮次取中位数。私有提交量使用 Windows PrivateUsage，工作集之和可能重复计算共享页面。双开先开文件工作区，再开开发者工具。双开行仅比较内存和进程数，没有将两个异步窗口的耗时相加。未单独采集显存。",
    "- [原始读数](S6-perf.jsonl) · [测试程序](../perf/run.py) · [计时代码](../perf/frame.rs) · [架构与验收](S6.md)",
    "",
]
for key in ["pair", "zip"]:
    print(key, a[key], b[key])
print("\n".join(s[:32]))
(out / "S6-perf.jsonl").write_bytes(data.read_bytes())
(out / "S6-performance.md").write_text("\n".join(s), encoding="utf-8")
