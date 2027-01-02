"""Build signed GitHub release assets. This tool never contacts or publishes to GitHub."""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
from pathlib import Path
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

ROOT = Path(__file__).resolve().parents[1]


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha(p):
    with p.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def version(text):
    require(re.fullmatch(r"2\.\d+\.\d+", text), f"Invalid stable version {text}")
    return tuple(map(int, text.split(".")))


def package(out, source):
    with ZipFile(out, "x", compression=ZIP_DEFLATED) as z:
        info = ZipInfo(source.name)
        info.compress_type = ZIP_DEFLATED
        with source.open("rb") as src, z.open(info, "w") as dst:
            shutil.copyfileobj(src, dst, 1024 * 1024)


def release(args):
    tag = args.tag
    require(
        re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,99}", tag), "Invalid release tag"
    )
    version(args.min_host)
    dest = args.output.resolve()
    dest.mkdir(exist_ok=True, parents=True)
    assets = dest / "plugin-releases" / tag
    require(
        not assets.exists(), f"Choose a new release tag or output directory: {assets}"
    )
    key = args.key.resolve(strict=True)
    pack = args.pack.resolve(strict=True)

    def run(op, src, dst):
        subprocess.run([pack, key, op, src, dst], check=True)

    prev = {}
    generation = args.generation or int(time.time())
    if args.previous:
        src = args.previous
        run("--verify-catalog", src / "plugins.json", src / "plugins.sig")
        old = json.loads((src / "plugins.json").read_bytes())
        require(generation > old["generation"], "Catalog generation must increase")
        prev = {o["app"]["id"]: o for o in old["plugins"]}
        require(all(o["release"] != tag for o in prev.values()), "Use a new tag")
    manifest = prev.copy()
    paths = args.package or []
    if args.base:
        require(not paths, "Use --package only for incremental releases")
        paths = sorted((args.base / "plugins").glob("*.djn"))
    require(
        paths and (args.base or prev),
        "Incremental releases need a previous signed index and a package",
    )
    with tempfile.TemporaryDirectory(dir=dest, prefix=".assets-") as temp:
        work = Path(temp)
        files = work / "files"
        files.mkdir()
        seen = set()
        for path in paths:
            path = path.resolve(strict=True)
            meta = work / "manifest.json"
            run("--verify-plugin", path, meta)
            app = json.loads(meta.read_bytes())
            pid = app["id"]
            require(pid not in seen, f"Duplicate plugin {pid}")
            seen.add(pid)
            require(
                path.name == f"{pid}-{app['version']}.djn", "Incorrect package filename"
            )
            src = json.loads((ROOT / "plugins" / pid / "app.json").read_bytes())
            expected = json.loads(json.dumps(app))
            expected["runtime"].pop("abi", None)
            for k in ["background", "keywords", "icon", "actions", "order"]:
                if k not in src and not expected.get(k):
                    expected.pop(k, None)
            require(src == expected, f"{pid} package metadata differs from source")
            if not args.base and app["api"] == 3:
                require(
                    app["runtime"]["abi"] == prev["settings"]["app"]["runtime"]["abi"],
                    "Incompatible GPUI build. Release a matching host and runtime first.",
                )
            archive = files / (path.stem + ".zip")
            package(archive, path)
            digest = sha(archive)
            if pid in prev:
                last = prev[pid]
                prior = version(last["app"]["version"])
                current = version(app["version"])
                require(current >= prior, f"{pid} downgrade rejected")
                if prior == current:
                    require(
                        app == last["app"] and digest == last["sha256"],
                        f"{pid} changed at same version, bump version",
                    )
                    archive.unlink()
                    continue
            manifest[pid] = dict(
                app=app,
                release=tag,
                minHost=args.min_host,
                size=archive.stat().st_size,
                sha256=digest,
            )
        if args.base:
            require(
                seen == {p.parent.name for p in (ROOT / "plugins").glob("*/app.json")},
                "Incomplete release",
            )
        require(
            args.base or any(files.glob("*.zip")), "No new plugin version to publish"
        )
        if args.base and args.previous and not any(files.glob("*.zip")):
            shutil.copyfile(args.previous / "plugins.json", files / "plugins.json")
            shutil.copyfile(args.previous / "plugins.sig", files / "plugins.sig")
            run("--verify-catalog", files / "plugins.json", files / "plugins.sig")
            build_online(args.base.resolve(strict=True), files, work, dest, run)
            print("Reused verified plugin catalog for host release (0 new packages)")
            return
        index = dict(
            schema=1,
            generation=generation,
            plugins=sorted(
                manifest.values(), key=lambda x: (x["app"]["order"], x["app"]["id"])
            ),
        )
        (files / "plugins.json").write_bytes(
            (json.dumps(index, ensure_ascii=False, indent=2) + "\n").encode()
        )
        run("--catalog", files / "plugins.json", files / "plugins.sig")
        run("--verify-catalog", files / "plugins.json", files / "plugins.sig")
        if args.base:
            build_online(args.base.resolve(strict=True), files, work, dest, run)
        assets.parent.mkdir(exist_ok=True)
        files.rename(assets)
    print("Release assets", assets, len(list(assets.glob("*.zip"))), "new packages")
    print(
        "Release confirmation",
        hashlib.sha256(
            (assets / "plugins.json").read_bytes()
            + (assets / "plugins.sig").read_bytes()
        ).hexdigest(),
    )


def build_online(base, files, work, dest, run):
    ver = (base / "version.txt").read_text("ascii").strip()
    require(
        ver == (ROOT / "release-version.txt").read_text("ascii").strip(),
        "Wrong base release",
    )
    folder = f"Doujiao2-{ver}-Online"
    target = dest / (folder + "-win-x64.zip")
    require(not target.exists(), f"Keep previous ZIP: {target}")
    online = work / folder
    online.mkdir()
    for name in [
        "dj-core.exe",
        "dj-services.exe",
        "README.md",
        "version.txt",
        "dependencies.txt",
    ]:
        shutil.copyfile(base / name, online / name)
    shutil.copytree(base / "runtime", online / "runtime")
    for name in ["plugins.json", "plugins.sig"]:
        shutil.copyfile(files / name, online / name)
    members = sorted(p for p in online.rglob("*") if p.is_file())
    require(
        len(members) == 11 and not any(p.suffix == ".djn" for p in members),
        "Unexpected online payload",
    )
    sums = online / "SHA256SUMS.txt"
    sums.write_bytes(
        "".join(
            f"{sha(p)}  {p.relative_to(online).as_posix()}\r\n" for p in members
        ).encode("ascii")
    )
    run("--release", sums, online / "SHA256SUMS.sig")
    env = dict(os.environ, LOCALAPPDATA=str(work), APPDATA=str(work))
    subprocess.run(
        [online / "dj-core.exe", "--profile", "online-check", "--batch", "--self-test"],
        cwd=online,
        env=env,
        timeout=120,
        check=True,
    )
    temp = work / "online.zip"
    with ZipFile(temp, "x", compression=ZIP_DEFLATED) as z:
        for p in [*members, sums, online / "SHA256SUMS.sig"]:
            z.write(p, p.relative_to(work).as_posix())
    temp.rename(target)
    print("Online ZIP", target, target.stat().st_size, sha(target))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", type=Path, help="staged, signed full release")
    parser.add_argument(
        "--previous", type=Path, help="previous signed release directory"
    )
    parser.add_argument("--package", action="append", type=Path)
    parser.add_argument("--tag", required=True)
    parser.add_argument(
        "--min-host", default=(ROOT / "release-version.txt").read_text("ascii").strip()
    )
    parser.add_argument("--generation", type=int)
    parser.add_argument(
        "--pack", type=Path, default=ROOT / "target/host/release/dj-pack.exe"
    )
    parser.add_argument("--key", type=Path, default=ROOT / "build/local.key")
    parser.add_argument("--output", type=Path, required=True)
    release(parser.parse_args())
