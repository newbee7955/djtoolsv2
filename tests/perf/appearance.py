"""Check live appearance changes in the signed host on the private test desktop."""

import sys
import time
from pathlib import Path

from paired import ACTIVE, capture, until_pixel
from run import demo, wait
from tabs import box, children, ping, point, shot, showing


def exercise(start, job, root, profile, win, core, samples):
    main = win()

    def settings():
        return next(
            (
                view
                for label, view in children(main).items()
                if "应用设置" in label and showing(view)
            ),
            None,
        )

    wait(settings, "settings did not appear", 45)
    view = settings()
    ping(view)
    width, _ = box(view)
    with capture(view) as page:
        until_pixel(page, 22, 114, ACTIVE)
    with capture(main) as chrome:
        until_pixel(chrome, 4, 500, 0xF5F7F3)
        time.sleep(0.8)
        shot(main, "initial")
        # Settings has a left rail and three equal-width themes.
        for i, label, expected in [
            (2, "blue", 0x29160B),
            (1, "dark", 0x1B1815),
            (0, "light", 0xF5F7F3),
        ]:
            point(view, round(228 + (i + 0.5) * (width - 258) / 3), 218)
            until_pixel(chrome, 4, 500, expected)
            assert settings() == view
            ping(view)
            time.sleep(0.3)
            shot(main, label)
            print(label, "live update PASS", flush=True)


if __name__ == "__main__":
    if len(sys.argv) > 3:
        Path(sys.argv[3]).mkdir(parents=True, exist_ok=True)
    demo(
        Path(sys.argv[1]).resolve(strict=True),
        [],
        None,
        exercise,
        ("--open", "settings"),
    )
