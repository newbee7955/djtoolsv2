"""Build a per-user Windows installer from a trusted online or offline release ZIP."""

import argparse
import hashlib
import os
import re
import shutil
import subprocess
import tempfile
from pathlib import Path
from zipfile import ZipFile

import brand

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
BASE = {
    "dj-core.exe",
    "dj-services.exe",
    "README.md",
    "dependencies.txt",
    "version.txt",
}
SIDECARS = {"SHA256SUMS.txt", "SHA256SUMS.sig"}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def release_info(stem, version):
    match = re.fullmatch(r"2\.(\d+)\.(\d+)(?:-preview\.(\d+))?", version)
    require(match, f"Unsupported 2.x host version: {version}")
    minor, patch, preview = match.groups()
    base = f"Preview{preview}" if preview else version
    suffix = re.fullmatch(
        rf"Doujiao2-{re.escape(base)}(?:-R([1-9]\d*))?(-Online)?-win-x64", stem
    )
    require(suffix, "Archive name must identify this host version and revision")
    revision = suffix[1] or "0"
    label = f"Preview {preview}" if preview else version
    if suffix[1]:
        label += f" R{revision}"
    if suffix[2]:
        label += " 在线版"
    # Stable follows all previews of the same base. R numbers order rebuilds only.
    parts = [2, int(minor), int(patch), int(preview or 65535), int(revision)]
    require(
        all(x < 65535 for x in parts[:3] + parts[4:])
        and (not preview or parts[3] < 65535),
        "Version component out of range",
    )
    return {
        "HostVersion": version,
        "ReleaseLabel": label,
        "BuildOrder": ".".join(f"{n:05}" for n in parts),
        "FileVersion": ".".join(map(str, parts[:3] + [int(preview or 0)])),
        "ProductName": f"豆角 2.{minor}",
    }


def validate_layout(paths, online=False):
    ids = set()
    runtime = set()
    libraries = set()
    channel = {"plugins.json", "plugins.sig"} if online else set()
    require(channel <= paths, "Incomplete online catalog")
    for name in paths - BASE - SIDECARS - channel:
        plugin = re.fullmatch(r"plugins/([a-z][a-z0-9-]*)-\d+\.\d+\.\d+\.djn", name)
        if plugin:
            require(plugin[1] not in ids, f"Duplicate plugin: {name}")
            ids.add(plugin[1])
            continue
        item = re.fullmatch(
            r"runtime/(\d+\.\d+\.\d+)/(dj-ui\.exe|dj_gpui_v1\.dll|ui\.sig|std-[a-f0-9]{16}\.dll)",
            name,
        )
        require(item, f"Unexpected release file: {name}")
        runtime.add(item[1])
        libraries.add(item[2])
    expected = {p.parent.name for p in (ROOT / "plugins").glob("*/app.json")}
    require(
        not ids if online else ids == expected and "settings" in ids,
        f"Plugin set mismatch: {ids ^ expected}",
    )
    require(
        len(runtime) == 1
        and len(libraries) == 4
        and {"dj-ui.exe", "dj_gpui_v1.dll", "ui.sig"} <= libraries,
        "Incomplete runtime",
    )
    require((BASE | SIDECARS) <= paths, "Incomplete base release")


def stage(archive, expected_hash, dest):
    # Check the trusted, separately supplied archive digest before parsing or
    # executing any member. Extract from the same handle, never from dist/*.
    with archive.open("rb") as stream:
        require(
            re.fullmatch("[0-9a-fA-F]{64}", expected_hash)
            and hashlib.file_digest(stream, "sha256").hexdigest()
            == expected_hash.lower(),
            "Archive SHA-256 mismatch",
        )
        stream.seek(0)
        with ZipFile(stream) as z:
            prefix = archive.stem.removesuffix("-win-x64") + "/"
            names = z.namelist()
            paths = {name.removeprefix(prefix) for name in names}
            require(
                len(paths) == len(names) and all(n.startswith(prefix) for n in names),
                "Invalid release root or duplicate entries",
            )
            online = archive.stem.endswith("-Online-win-x64")
            validate_layout(paths, online)
            if online:
                require(
                    z.getinfo(prefix + "plugins.sig").file_size == 64
                    and 0 < z.getinfo(prefix + "plugins.json").file_size <= 524288,
                    "Invalid online catalog",
                )
            require(
                sum(i.file_size for i in z.infolist()) <= 2 * 1024**3
                and z.getinfo(prefix + "SHA256SUMS.txt").file_size <= 65536
                and z.getinfo(prefix + "SHA256SUMS.sig").file_size == 64,
                "Bad release size",
            )
            index = z.read(prefix + "SHA256SUMS.txt").decode("ascii").splitlines()
            hashes = {}
            for line in index:
                h, name = line.split("  ", 1)
                require(
                    re.fullmatch("[A-Fa-f0-9]{64}", h) and name not in hashes,
                    "Bad SHA list",
                )
                hashes[name] = h.lower()
            require(
                set(hashes) == paths - SIDECARS, "File list does not match manifest"
            )
            for name in sorted(paths):
                target = dest / name
                target.parent.mkdir(exist_ok=True, parents=True)
                with z.open(prefix + name) as src, target.open("xb") as out:
                    shutil.copyfileobj(src, out, 1024 * 1024)
                if name in hashes:
                    require(digest(target) == hashes[name], f"Modified file: {name}")
    version = (dest / "version.txt").read_text("ascii").strip()
    require(
        version == (ROOT / "release-version.txt").read_text("ascii").strip(),
        "Wrong host release-version.txt",
    )
    definitions = release_info(archive.stem, version)
    if online:
        definitions["OnlineEdition"] = "1"
    definitions["CurrentRuntime"] = next(
        name.split("/")[1] for name in paths if name.startswith("runtime/")
    )
    print(f"Checked {len(paths)} members of {archive.name}", flush=True)
    return definitions, paths


def compiler(explicit):
    candidates = (
        [explicit]
        if explicit
        else [
            os.getenv("ISCC"),
            shutil.which("ISCC.exe"),
            Path(os.getenv("ProgramFiles(x86)", "C:/Program Files (x86)"))
            / "Inno Setup 6/ISCC.exe",
            Path(os.getenv("LOCALAPPDATA", "")) / "Programs/Inno Setup 6/ISCC.exe",
        ]
    )
    for path in candidates:
        if path and Path(path).is_file():
            return Path(path).resolve()
    raise FileNotFoundError("Specify Inno Setup 6.4+ with --iscc or ISCC")


def build(archive, sha256, iscc, output):
    archive = archive.resolve(strict=True)
    output.mkdir(parents=True, exist_ok=True)
    installer = output / (archive.stem + "-Setup.exe")
    checksum = installer.with_suffix(".exe.sha256")
    require(
        not installer.exists() and not checksum.exists(),
        f"Keep existing build: {installer}",
    )
    with tempfile.TemporaryDirectory(prefix="doujiao2-setup-") as folder:
        work = Path(folder)
        payload = work / "payload"
        options, paths = stage(archive, sha256, payload)
        # This never starts the user's manager, touches the real profile or signs a new package.
        env = dict(
            os.environ, APPDATA=folder, LOCALAPPDATA=folder, TEMP=folder, TMP=folder
        )
        subprocess.run(
            [
                payload / "dj-core.exe",
                "--profile",
                "setup-check",
                "--self-test",
                "--batch",
            ],
            env=env,
            cwd=payload,
            timeout=180,
            check=True,
        )
        print("Host self-test passed", flush=True)
        files = []
        for name in sorted(paths):
            path = Path(name)
            dest = "{app}" if path.parent == Path(".") else "{app}\\" + str(path.parent)
            files.append(
                f'Source: "payload\\{path}"; DestDir: "{dest}"; Flags: ignoreversion'
            )
        (work / "files.iss").write_text("\n".join(files) + "\n", encoding="utf-8-sig")
        for name in ("setup.iss", "zh-CN.isl"):
            shutil.copyfile(HERE / name, work / name)
        shutil.copyfile(ROOT / "native/resources/doujiao.ico", work / "doujiao.ico")
        brand.generate(ROOT / "native/resources/doujiao.ico", work)
        subprocess.run(
            [
                iscc,
                "/Q",
                f"/O{work}",
                "/F" + installer.stem,
                *(f"/D{k}={v}" for k, v in options.items()),
                "setup.iss",
            ],
            cwd=work,
            check=True,
        )
        built = work / installer.name
        h = digest(built)
        with built.open("rb") as source, installer.open("xb") as out:
            shutil.copyfileobj(source, out, 1024 * 1024)
        require(digest(installer) == h, "Output differs from compiler result")
        with checksum.open("x", encoding="ascii", newline="\n") as out:
            out.write(f"{h}  {installer.name}\n")
    print(f"{installer}  {installer.stat().st_size:,} bytes\nSHA-256  {h}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--sha256", required=True, help="Trusted full ZIP SHA-256")
    parser.add_argument("--iscc", help="Path to Inno Setup compiler")
    parser.add_argument("--output", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    build(args.archive, args.sha256, compiler(args.iscc), args.output.resolve())
