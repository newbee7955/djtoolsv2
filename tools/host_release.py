"""Build signed GitHub host release assets. This tool never contacts or publishes to GitHub."""

import argparse
import hashlib
import json
import re
import subprocess
import tempfile
import time
import unicodedata
from pathlib import Path
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
LIMIT = 65536
MAX_ARTIFACT = 512 << 20
MAX_NOTES_BYTES = 2048
SIDECARS = {"SHA256SUMS.txt", "SHA256SUMS.sig"}
TAG_RE = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,99}")
SEMVER_RE = re.compile(
    r"(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)"
    r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def version(text):
    require(
        isinstance(text, str) and re.fullmatch(r"2\.\d+\.\d+", text),
        f"Invalid stable version {text}",
    )
    return tuple(map(int, text.split(".")))


def read_notes(path):
    raw = path.resolve(strict=True).read_bytes()
    try:
        notes = raw.decode("utf-8").replace("\r\n", "\n")
    except UnicodeDecodeError as exc:
        raise ValueError("Release notes must be valid UTF-8") from exc
    require(
        len(notes.encode("utf-8")) <= MAX_NOTES_BYTES,
        f"Release notes exceed {MAX_NOTES_BYTES} UTF-8 bytes",
    )
    require(
        all(c == "\n" or unicodedata.category(c) != "Cc" for c in notes),
        "Release notes contain disallowed control characters",
    )
    return notes


def inspect_zip(path, prefix, expected_version, key, pack):
    """Validate ZIP member hashes and verify SHA256SUMS.sig using dj-pack.exe."""
    with path.open("rb") as stream, ZipFile(stream) as z:
        names = z.namelist()
        require(names, f"Empty release archive: {path.name}")
        require(
            all(n.startswith(prefix) for n in names),
            f"Unexpected root prefix in {path.name}; expected {prefix}",
        )
        paths = {n.removeprefix(prefix) for n in names}
        require(len(paths) == len(names), f"Duplicate entries in {path.name}")
        require(
            SIDECARS <= paths,
            f"Missing SHA256SUMS.txt or SHA256SUMS.sig in {path.name}",
        )
        require(
            z.getinfo(prefix + "SHA256SUMS.txt").file_size <= LIMIT,
            f"SHA256SUMS.txt too large in {path.name}",
        )
        require(
            z.getinfo(prefix + "SHA256SUMS.sig").file_size == 64,
            f"SHA256SUMS.sig must be 64 bytes in {path.name}",
        )
        sums_bytes = z.read(prefix + "SHA256SUMS.txt")
        sig_bytes = z.read(prefix + "SHA256SUMS.sig")
        with tempfile.TemporaryDirectory(prefix="dj-verify-release-") as temp:
            sums_path = Path(temp) / "SHA256SUMS.txt"
            sig_path = Path(temp) / "SHA256SUMS.sig"
            sums_path.write_bytes(sums_bytes)
            sig_path.write_bytes(sig_bytes)
            proc = subprocess.run(
                [pack, key, "--verify-release", sums_path, sig_path],
                check=False,
            )
            require(
                proc.returncode == 0,
                f"SHA256SUMS.sig verification failed in {path.name}",
            )
        require(
            "version.txt" in paths,
            f"Missing version.txt in {path.name}",
        )
        zip_version = z.read(prefix + "version.txt").decode("ascii").strip()
        require(
            zip_version == expected_version,
            f"version.txt mismatch in {path.name}: {zip_version} != {expected_version}",
        )

        hashes = {}
        sums_lines = sums_bytes.decode("ascii").splitlines()
        for line in sums_lines:
            require("  " in line, f"Malformed SHA256SUMS.txt line in {path.name}")
            digest, rel = line.split("  ", 1)
            require(
                re.fullmatch(r"[A-Fa-f0-9]{64}", digest) and rel not in hashes,
                f"Invalid or duplicate SHA256SUMS.txt entry in {path.name}: {rel}",
            )
            hashes[rel] = digest.lower()

        require(
            set(hashes) == paths - SIDECARS,
            f"SHA256SUMS.txt member set mismatch in {path.name}",
        )

        runtime_entries = []
        for rel in sorted(hashes):
            with z.open(prefix + rel) as member:
                got = hashlib.file_digest(member, "sha256").hexdigest()
            require(
                got == hashes[rel],
                f"Checksum mismatch for {rel} in {path.name}",
            )
            m = re.fullmatch(r"runtime/([^/]+)/dj_gpui_v1\.dll", rel)
            if m:
                runtime_entries.append((m.group(1), got))

        require(
            len(runtime_entries) == 1,
            f"Expected exactly one runtime/<ver>/dj_gpui_v1.dll in {path.name}",
        )
        rt_ver, rt_abi = runtime_entries[0]
        require(
            SEMVER_RE.fullmatch(rt_ver),
            f"Invalid runtime version {rt_ver} in {path.name}",
        )
        return rt_ver, rt_abi


def artifact_entry(path):
    require(path.is_file(), f"Missing release artifact: {path}")
    size = path.stat().st_size
    require(
        1 <= size <= MAX_ARTIFACT,
        f"Artifact size out of range for {path.name}: {size}",
    )
    return {
        "file": path.name,
        "size": size,
        "sha256": sha(path),
    }


def release(args):
    tag = args.tag
    require(TAG_RE.fullmatch(tag), "Invalid release tag")
    ver = (ROOT / "release-version.txt").read_text("ascii").strip()
    cur_ver = version(ver)
    notes = read_notes(args.notes)

    dest = args.output.resolve()
    dest.mkdir(exist_ok=True, parents=True)
    assets = dest / "host-releases" / tag
    require(
        not assets.exists(), f"Choose a new release tag or output directory: {assets}"
    )

    dist = args.dist.resolve(strict=True)
    key = args.key.resolve(strict=True)
    pack = args.pack.resolve(strict=True)

    def run(op, src, dst):
        subprocess.run([pack, key, op, src, dst], check=True)

    generation = int(time.time()) if args.generation is None else args.generation
    require(generation > 0, "Release generation must be a positive integer")

    if args.previous:
        prev_dir = args.previous.resolve(strict=True)
        prev_json = prev_dir / "release.json"
        prev_sig = prev_dir / "release.sig"
        require(
            prev_json.is_file() and prev_sig.is_file(),
            "Previous release directory must contain release.json and release.sig",
        )
        run("--verify-host-release", prev_json, prev_sig)
        old = json.loads(prev_json.read_bytes())
        old_gen = old.get("generation")
        require(
            isinstance(old_gen, int)
            and not isinstance(old_gen, bool)
            and generation > old_gen,
            "Release generation must increase",
        )
        require(
            cur_ver > version(old.get("version")),
            f"Host version must increase above {old.get('version')}",
        )
        require(tag != old.get("tag"), "Use a new tag")

    names = {
        "onlineZip": f"Doujiao2-{ver}-Online-win-x64.zip",
        "offlineZip": f"Doujiao2-{ver}-win-x64.zip",
        "onlineSetup": f"Doujiao2-{ver}-Online-win-x64-Setup.exe",
        "offlineSetup": f"Doujiao2-{ver}-win-x64-Setup.exe",
    }
    artifacts = {field: artifact_entry(dist / name) for field, name in names.items()}

    online_rt_ver, online_rt_abi = inspect_zip(
        dist / names["onlineZip"], f"Doujiao2-{ver}-Online/", ver, key, pack
    )
    offline_rt_ver, offline_rt_abi = inspect_zip(
        dist / names["offlineZip"], f"Doujiao2-{ver}/", ver, key, pack
    )
    require(
        online_rt_ver == offline_rt_ver,
        f"runtimeVersion mismatch between online ({online_rt_ver}) and offline ({offline_rt_ver}) ZIPs",
    )
    require(
        online_rt_abi == offline_rt_abi,
        f"runtimeAbi mismatch between online ({online_rt_abi}) and offline ({offline_rt_abi}) ZIPs",
    )

    manifest = {
        "schema": 1,
        "generation": generation,
        "version": ver,
        "tag": tag,
        "runtimeVersion": online_rt_ver,
        "runtimeAbi": online_rt_abi,
        "notes": notes,
        "artifacts": artifacts,
    }
    data = (json.dumps(manifest, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    require(len(data) <= LIMIT, f"Host release manifest exceeds {LIMIT} bytes")

    with tempfile.TemporaryDirectory(dir=dest, prefix=".host-assets-") as temp:
        files = Path(temp) / "files"
        files.mkdir()
        (files / "release.json").write_bytes(data)
        run("--host-release", files / "release.json", files / "release.sig")
        run("--verify-host-release", files / "release.json", files / "release.sig")
        assets.parent.mkdir(exist_ok=True, parents=True)
        files.rename(assets)

    sig = (assets / "release.sig").read_bytes()
    require(len(sig) == 64, "Invalid generated signature size")
    print("Release assets", assets)
    print("Release confirmation", hashlib.sha256(data + sig).hexdigest())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--dist",
        type=Path,
        required=True,
        help="directory containing the 4 release artifacts",
    )
    parser.add_argument("--tag", required=True, help="GitHub release tag")
    parser.add_argument(
        "--notes", type=Path, required=True, help="plain-text UTF-8 release notes file"
    )
    parser.add_argument(
        "--previous", type=Path, help="previous signed host release directory"
    )
    parser.add_argument("--generation", type=int)
    parser.add_argument(
        "--pack", type=Path, default=ROOT / "target/host/release/dj-pack.exe"
    )
    parser.add_argument("--key", type=Path, default=ROOT / "build/local.key")
    parser.add_argument("--output", type=Path, required=True)
    release(parser.parse_args())
