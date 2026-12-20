"""Select a hashed test FFmpeg in the isolated profile, never via machine PATH."""

import ctypes as c
import hashlib
import json
import os
import shutil
from pathlib import Path

from run import B, P, expect, fn, k, w


def fixture_media(root, profile, media):
    class Blob(c.Structure):
        _fields_ = [("length", w.DWORD), ("data", P)]

    def blob(data):
        return Blob(len(data), c.cast(c.c_char_p(data), P))

    assert root == Path(os.environ["LOCALAPPDATA"]) / "Doujiao2" / "profiles" / profile
    assert profile.startswith("perf-") and root.parents[2].name.startswith("djbench-")
    path = media.resolve(strict=True)
    assert path.name.lower() == "ffmpeg.exe"
    with path.open("rb") as source:
        digest = hashlib.file_digest(source, "sha256").hexdigest()
    # Match settings' import-by-copy layout. The workspace itself is a
    # protected application directory and cannot serve as a user media path.
    target = root / "media" / f"ffmpeg-{digest}.exe"
    target.parent.mkdir(exist_ok=True)
    with path.open("rb") as src, target.open("xb") as dst:
        shutil.copyfileobj(src, dst)
    doc = json.dumps(
        {
            "mode": "System",
            "address": "",
            "user": "",
            "password": "",
            "workspace": None,
            "downloads": None,
            "media_path": str(target),
            "media_hash": digest,
            "package": "",
            "auto_check": False,
            "auto_feed": False,
            "feed": "",
        }
    ).encode()
    bind = b"Doujiao2/native-settings/v1"
    protect = fn(c.WinDLL("crypt32"), "CryptProtectData", B, P, P, P, P, P, w.DWORD, P)
    out = Blob()
    expect(
        protect(
            c.byref(blob(doc)), None, c.byref(blob(bind)), None, None, 1, c.byref(out)
        )
    )
    try:
        with (root / "preferences.dat").open("xb") as f:
            f.write(c.string_at(out.data, out.length))
    finally:
        fn(k, "LocalFree", P, P)(out.data)
