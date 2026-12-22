"""Offline incremental release test using a real older signed package."""

import argparse
import hashlib
from importlib import import_module
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from unittest.mock import patch

from online import manifest, mirror

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
release = import_module("plugin_release")
confirm = import_module("confirm_plugins")


def confirmation(path):
    return hashlib.sha256(
        (path / "plugins.json").read_bytes() + (path / "plugins.sig").read_bytes()
    ).hexdigest()


def test(args):
    core = args.core.resolve(strict=True)
    assets = args.assets.resolve(strict=True)
    package = args.older.resolve(strict=True)
    key = args.key.resolve(strict=True)
    pack = args.pack.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="dj-feed-") as tmp:
        out = Path(tmp)
        prev = out / "plugin-releases" / "prior"
        prev.mkdir(parents=True)
        env = dict(os.environ, LOCALAPPDATA=tmp, APPDATA=tmp)

        def host(*cmd, ok=True):
            proc = subprocess.run(
                [core, "--batch", "--profile", "feedcheck", *cmd],
                env=env,
                cwd=core.parent,
                capture_output=True,
                timeout=100,
            )
            assert (proc.returncode == 0) == ok, (
                cmd,
                proc.returncode,
                proc.stderr.decode("utf8", "replace"),
            )
            return proc.stdout

        def sign(op, src, dst):
            subprocess.run([pack, key, op, src, dst], check=True, env=env)

        seed = confirm.verify(assets, assets.name, confirmation(assets))
        initial = json.loads((assets / "plugins.json").read_bytes())
        sign("--verify-plugin", package, out / "old.json")
        app = json.loads((out / "old.json").read_bytes())
        pid = app["id"]
        old = next(entry for entry in initial["plugins"] if entry["app"]["id"] == pid)
        current = old["app"]
        zipfile = prev / (package.stem + ".zip")
        release.package(zipfile, package)
        old.update(
            app=app,
            release=prev.name,
            size=zipfile.stat().st_size,
            sha256=release.sha(zipfile),
        )
        (prev / "plugins.json").write_bytes(
            json.dumps(initial, ensure_ascii=False).encode()
        )
        sign("--catalog", prev / "plugins.json", prev / "plugins.sig")
        new = out / "plugin-releases" / "incremental"
        options = argparse.Namespace(
            base=None,
            package=[args.packages / f"{pid}-{current['version']}.djn"],
            pack=pack,
            key=key,
            output=out,
            previous=prev,
            tag=new.name,
            generation=seed["generation"] + 1,
            min_host=old["minHost"],
        )
        release.release(options)
        assert len(list(new.glob("*.zip"))) == 1
        digest = confirmation(new)
        index = confirm.verify(new, new.name, digest)
        unchanged = [e for e in index["plugins"] if e["app"]["id"] != pid]
        assert len(unchanged) == 15 and all(e in seed["plugins"] for e in unchanged)
        assert (
            next(e for e in index["plugins"] if e["app"]["id"] == pid)["app"] == current
        )
        for change in ["same version", "stale", "signature", "extra file"]:
            options.previous = new
            options.tag = "rejected"
            options.generation = index["generation"] + (0 if change == "stale" else 1)
            try:
                if change == "signature":
                    confirm.verify(new, new.name, "f" * 64)
                elif change == "extra file":
                    sample = new / "unapproved.txt"
                    sample.write_text("no", encoding="utf8")
                    try:
                        confirm.verify(new, new.name, digest)
                    finally:
                        sample.unlink()
                else:
                    release.release(options)
            except ValueError:
                pass
            else:
                raise AssertionError(change)
        published = []

        def fake_gh(*cmd):
            if cmd[0] == "view":
                return json.dumps(
                    dict(tagName=new.name, isDraft=True, isPrerelease=False)
                )
            if cmd[0] == "list":
                return json.dumps([dict(tagName=prev.name, isLatest=True)])
            if cmd[0] == "download":
                src = new if cmd[1] == new.name else prev
                shutil.copytree(src, cmd[3], dirs_exist_ok=True)
                return ""
            assert cmd == ("edit", new.name, "--draft=false", "--latest")
            published.append(cmd)
            return "simulated publish OK"

        with patch.object(confirm, "gh", fake_gh):
            confirm.publish(new.name, digest, prev.name)
            assert len(published) == 1
        with mirror(new) as s:
            env["DOUJIAO_PLUGIN_SOURCE"] = os.environ["DOUJIAO_PLUGIN_SOURCE"]
            host("--init")
            host("--install", package)
            host("--sync-plugins")
            assert json.loads(host("--list-online")) == index
            s.tag = prev.name
            host("--sync-plugins", ok=False)
            assert json.loads(host("--list-online")) == index
            host("--install-online", pid)
            assert manifest(json.loads(host("--list"))[pid]) == current
            host("--rollback", pid)
            assert manifest(json.loads(host("--list"))[pid]) == app
        print(
            "PASS signed incremental release, 15 links retained, stale index rejected, one real update and rollback"
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ["core", "assets", "packages", "older"]:
        parser.add_argument(name, type=Path)
    parser.add_argument(
        "--pack", type=Path, default=ROOT / "target/host/release/dj-pack.exe"
    )
    parser.add_argument("--key", type=Path, default=ROOT / "build/local.key")
    test(parser.parse_args())
