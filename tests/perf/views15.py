"""Exercise all installed views on an isolated Windows desktop with synthetic data."""

import ctypes as c
import json
import sys
import time
from pathlib import Path

from lists14 import seed
from PIL import Image, ImageDraw
from run import B, H, demo, expect, fn, u, w, wait
from tabs import box, children, parent, ping, shot, showing


def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert u.GetDpiForWindow(main) == 96 and profile.startswith("perf-")
    seed(root, profile)
    apps = json.loads((root / "native-v1/apps.json").read_bytes())
    ids = sorted(apps, key=lambda p: apps[p]["current"]["order"])
    assert len(ids) == 16
    resize = fn(u, "SetWindowPos", B, H, H, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
    handles = {}
    for kind, width, height in [
        ("wide", 1420, 870),
        ("small", 990, 594),
        ("dark", 990, 594),
        ("light", 1420, 870),
    ]:
        if kind in ("dark", "light"):
            # Live theme reload on existing tabs. Only adjust our isolated profile.
            assert root.name == profile and (
                kind != "dark" or not (root / "theme.json").exists()
            )
            spec = {
                "version": 1,
                "base": kind,
                "density": "relaxed" if kind == "dark" else "compact",
                "font_size": 16 if kind == "dark" else 14,
                "radius": 8,
                "colors": {},
            }
            tmp = root / "audit-theme.tmp"
            tmp.write_text(json.dumps({"active": spec, "saved": []}), encoding="utf8")
            tmp.replace(root / "theme.json")
            time.sleep(1.1)

        expect(resize(main, 0, 0, 0, width, height, 0x14))
        for i, app in enumerate(ids):
            title = apps[app]["current"]["title"]
            expect(u.PostMessageW(main, 0x111, 1001 + i * 10, 0))

            def active(title=title):
                return next(
                    (
                        h
                        for text, h in children(main).items()
                        if title in text and showing(h) and parent(h) == main
                    ),
                    None,
                )

            wait(active, app, 30)
            h = active()
            assert handles.setdefault(app, h) == h
            time.sleep(0.8 if kind == "wide" else 0.47)
            ping(h)
            assert (
                active() == h
                and sum(bool(showing(x)) for x in children(main).values()) == 1
            )
            shot(h, kind + "-" + app)
            with Image.open(screens / f"{kind}-{app}.png") as view:
                assert view.size == box(h)
                assert len(view.getcolors(2000000)) > 12, app
                if kind in ("dark", "light"):
                    histogram = view.convert("L").histogram()
                    dark_fraction = sum(histogram[:110]) / sum(histogram)
                    assert (
                        dark_fraction > 0.52 if kind == "dark" else dark_fraction < 0.32
                    ), (kind, app, dark_fraction)
            print(kind, app, box(h), flush=True)
        # Generated thumbnail index is for human review only. The full captured
        # frames remain available so a hidden button cannot pass on colour alone.
        for group in range(2):
            index = Image.new("RGB", (1640, 2120), "#d6dce0")
            draw = ImageDraw.Draw(index)
            for j, app in enumerate(ids[group * 8 : group * 8 + 8]):
                x = 820 * (j % 2)
                y = 530 * (j // 2)
                with Image.open(screens / f"{kind}-{app}.png") as view:
                    view.thumbnail((816, 504))
                    index.paste(view, (x, y + 20))
                draw.text((x + 8, y + 3), app, fill="black")
            index.save(screens / f"{kind}-{group}.png")
    print("16 wide, 16 small, 16 dark, 16 light panes, reused HWNDs PASS", flush=True)


if __name__ == "__main__":
    core = Path(sys.argv[1]).resolve(strict=True)
    out = Path(sys.argv[2]).resolve()
    out.mkdir(parents=True, exist_ok=False)
    sys.argv[:] = [sys.argv[0], str(core), "--screens", str(out)]
    demo(core, [], out, scenario, ("--center",))
