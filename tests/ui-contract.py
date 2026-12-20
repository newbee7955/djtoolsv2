"""Guard the shared visual contract in source and the resolved native graph."""

import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(path):
    return (ROOT / path).read_text(encoding="utf8")


def require(ok, error):
    if not ok:
        raise ValueError(error)


def keywords(values):
    return (
        isinstance(values, list)
        and 1 <= len(values) <= 32
        and all(
            isinstance(s, str) and s.strip() and len(s.encode()) <= 112 for s in values
        )
    )


def check_plugins():
    icons = read("crates/visual/src/icons.rs")
    modes = read("build.ps1").split("$modes = [ordered]@{", 1)[1].split("}", 1)[0]
    ids = set()
    stats = {2: 0, 3: 0}
    for path in sorted((ROOT / "plugins").glob("*/app.json")):
        meta = json.loads(path.read_bytes())
        name = meta["id"]
        require(name == path.parent.name and name not in ids, str(path))
        require("'" + name + "'=" in modes, "missing distribution mode " + name)
        ids.add(name)
        api = meta["api"]
        require(api in stats and meta["runtime"]["api"] == 2, name + " API")
        stats[api] += 1
        require('"' + meta["icon"] + '"' in icons, name + " unknown vector icon")
        words = meta["keywords"]
        require(keywords(words), name + " invalid search terms")
        require(any(re.search("[一-鿿]", w) for w in words), name + " Chinese search")
        require(
            sum(bool(re.fullmatch("[a-z0-9]+", w)) for w in words) >= 2,
            name + " add pinyin and initials",
        )
        actions = meta.get("actions", [])
        require(len(actions) <= 16, name + " excessive actions")
        for action in actions:
            require(keywords([action["title"]]), name + " action label")
            require(keywords(action["keywords"]), name + " action search")
            args = action["args"]
            require(
                len(args) == 1
                and re.fullmatch(
                    r"--(?:ask|signal=capture|section=[a-z][a-z0-9-]{0,59})", args[0]
                ),
                name + " invalid action",
            )
        ui = path.parent / "ui"
        if api == 2:
            require((ui / "surface.rs").is_file(), name + " missing API 2 surface")
        else:
            require((ui / "mod.rs").is_file(), name + " missing API 3 layout")
        for source in ui.rglob("*.rs"):
            code = read(source)
            require(
                not re.search(r"\b(?:Input|Textarea)::new\s*\(", code),
                f"{source} must use kit::input/search/textarea",
            )
            if name != "settings":
                require(
                    "theme.json" not in code, f"{source} must use the theme watcher"
                )
    require(ids == set(re.findall(r"'([a-z0-9-]+)'=", modes)), "stale build mode")
    require(all(stats.values()) and len(ids) >= 12, "missing current plugins")
    for name in ("image-editor", "lan-transfer"):
        source = read(f"plugins/{name}/ui/mod.rs")
        require("toolbar" in source and "tool(" in source, name + " shared toolbar")
    print("Manifest, vectors, search, actions and UI paths PASS", stats)


def check_renderers():
    renderer = read("runtime/ui/src/main.rs")
    plugin = "\n".join(
        read(p) for p in (ROOT / "plugins/runtime-window/src").rglob("*.rs")
    )
    require("runtime/ui/src/kit.rs" in plugin, "API 3 must share API 2 kit")
    for api, src in [(2, renderer), (3, plugin)]:
        for part in ("kit::watch(", "kit::root(", "kit::control("):
            require(part in src, f"missing {part} in API {api}")
    kit = read("runtime/ui/src/kit.rs")
    for part in (
        "control",
        "tool",
        "input",
        "search",
        "textarea",
        "dropdown",
        "badge",
        "table_row",
        "status",
        "empty",
        "modal",
        "menu_item",
        "row_actions",
        "split",
        "glyph",
    ):
        require("pub fn " + part + "(" in kit, "missing common " + part)
    require("capture_key_down" in kit and "dock::shortcut" in kit, "lost focused keys")
    for path in (
        "samba-manager/ui/sidebar.rs",
        "markdown-editor/ui/documents.rs",
        "clipboard-history/ui/mod.rs",
    ):
        require("kit::row_actions(" in read("plugins/" + path), path + " row menu")
    require(
        ".context_menu(" in kit and ".dropdown_menu_with_anchor(" in kit,
        "both menu triggers required",
    )
    print("Shared component and shortcut wiring PASS")


def check_streaming():
    roots = [meta.parent / "ui" for meta in (ROOT / "plugins").glob("*/app.json")]
    roots.extend([ROOT / "runtime/ui/src", ROOT / "native/src"])
    forbidden = re.compile(
        r'["“](?:上一页|下一页|上页|下页|上一批|下一批|点击加载更多|加载更多|查看更多|更多结果|加载更早)(?:[ .…→←·"]|$)'
    )
    users = set()
    for root in roots:
        for file in root.rglob("*.rs"):
            contents = file.read_text(encoding="utf8")
            require(
                not forbidden.search(contents),
                f"list needs automatic continuation in {file}",
            )
            require(
                not re.search(r"(EmptyWorkingSet|SetProcessWorkingSetSize)", contents),
                f"working-set trim in {file}",
            )
            if "kit::more(" in contents:
                users.add(root.parent.name)
    required = {
        "time-album",
        "knowledge-base",
        "image-editor",
        "clipboard-history",
        "settings",
        "video-downloader",
        "object-storage",
        "samba-manager",
        "ui",
    }
    require(required <= users, f"missing shared footer in {required - users}")
    kit = read("runtime/ui/src/kit.rs")
    require(
        all(
            word in kit
            for word in (
                "ImageLru",
                "remove_asset",
                "content_mask",
                "visible(cx",
                "加载失败",
                "重试",
            )
        ),
        "image or scroll contract",
    )
    require(
        "RowCursor" in read("plugins/file-workspace/ui/surface.rs"),
        "file workspace must stream",
    )
    require(
        "can_rest" in read("native/src/panes.rs")
        and "hidden_view" in read("plugins/runtime-service/src/lib.rs"),
        "idle must be verified",
    )
    print(
        "Automatic list continuation and resource policy PASS",
        len(roots) - 2,
        "plugins",
    )


def check_host():
    tree = subprocess.run(
        [
            "cargo",
            "tree",
            "--offline",
            "--locked",
            "--manifest-path",
            "native/Cargo.toml",
            "-e",
            "normal",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ],
        cwd=ROOT,
        check=True,
        capture_output=True,
        encoding="utf8",
    ).stdout
    packages = {line.split()[0] for line in tree.splitlines() if line.strip()}
    internal = {name for name in packages if name.startswith("dj-")}
    require(internal == {"dj-native", "dj-visual"}, f"host dependency leak: {internal}")
    for name in packages:
        require(
            not re.search(
                "gpui|sqlite|webview|webkit|wry|tauri|chromium|electron",
                name,
                re.IGNORECASE,
            ),
            "host must remain native: " + name,
        )
    print("Resolved Win32 dependencies PASS", len(packages), sorted(internal))


if __name__ == "__main__":
    check_plugins()
    check_renderers()
    check_streaming()
    check_host()
