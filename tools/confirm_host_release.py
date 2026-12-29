"""Check the exact host release payload approved by its signer, locally or on a draft."""

import argparse
import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path

REPO = "newbee7955/djtoolsv2"
MAX_MANIFEST = 65536
MAX_ARTIFACT = 512 << 20
TAG_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,99}")
HEX64_RE = re.compile(r"[a-f0-9]{64}")
ARTIFACT_SUFFIXES = {
    "onlineZip": ".zip",
    "offlineZip": ".zip",
    "onlineSetup": ".exe",
    "offlineSetup": ".exe",
}


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def parse_version(text):
    check(
        isinstance(text, str) and re.fullmatch(r"2\.\d+\.\d+", text),
        f"Invalid stable host version: {text}",
    )
    return tuple(map(int, text.split(".")))


def is_pos_int(value):
    return isinstance(value, int) and not isinstance(value, bool) and value > 0


def verify(folder, tag, confirmation):
    check(TAG_RE.fullmatch(tag), "Invalid tag")
    manifest_path = folder / "release.json"
    sig_path = folder / "release.sig"
    check(
        manifest_path.is_file() and sig_path.is_file(),
        "Missing release.json or release.sig",
    )
    data = manifest_path.read_bytes()
    sig = sig_path.read_bytes()
    check(
        len(data) <= MAX_MANIFEST
        and len(sig) == 64
        and HEX64_RE.fullmatch(confirmation)
        and hashlib.sha256(data + sig).hexdigest() == confirmation,
        "Wrong signed host release manifest or confirmation digest",
    )
    rel = json.loads(data)
    check(isinstance(rel, dict), "Invalid host release JSON")
    check(
        rel.get("schema") == 1 and is_pos_int(rel.get("generation")),
        "Invalid schema or generation",
    )
    parse_version(rel.get("version"))
    check(rel.get("tag") == tag, "Manifest tag mismatch")
    check(
        isinstance(rel.get("runtimeAbi"), str)
        and HEX64_RE.fullmatch(rel["runtimeAbi"]),
        "Invalid runtimeAbi",
    )
    artifacts = rel.get("artifacts")
    check(
        isinstance(artifacts, dict) and set(artifacts) == set(ARTIFACT_SUFFIXES),
        "Unexpected artifacts structure",
    )
    expected = {"release.json", "release.sig"}
    sidecars = {}
    for field, suffix in ARTIFACT_SUFFIXES.items():
        entry = artifacts[field]
        check(isinstance(entry, dict), f"Invalid artifact entry: {field}")
        name = entry.get("file")
        size = entry.get("size")
        digest = entry.get("sha256")
        check(
            isinstance(name, str)
            and 1 <= len(name) <= 128
            and len(name) > len(suffix)
            and ".." not in name
            and re.fullmatch(r"[A-Za-z0-9._-]+", name)
            and name.lower().endswith(suffix)
            and name not in expected,
            f"Unexpected artifact name for {field}: {name}",
        )
        check(
            is_pos_int(size) and size <= MAX_ARTIFACT,
            f"Invalid artifact size for {name}",
        )
        check(
            isinstance(digest, str) and HEX64_RE.fullmatch(digest),
            f"Invalid artifact digest for {name}",
        )
        expected.add(name)
        file = folder / name
        check(file.is_file(), f"Missing artifact: {name}")
        with file.open("rb") as f:
            check(
                file.stat().st_size == size
                and hashlib.file_digest(f, "sha256").hexdigest() == digest,
                f"Wrong artifact bytes: {name}",
            )
        sidecar = folder / f"{name}.sha256"
        if sidecar.exists():
            sidecars[sidecar.name] = (sidecar, name, digest)
    for sidecar_name, (sidecar, name, digest) in sidecars.items():
        check(sidecar.is_file(), f"Invalid checksum sidecar: {sidecar_name}")
        text = sidecar.read_text(encoding="ascii").strip()
        parts = text.split("  ", 1)
        check(
            len(parts) == 2
            and re.fullmatch(r"[A-Fa-f0-9]{64}", parts[0])
            and parts[0].lower() == digest
            and parts[1] == name,
            f"Checksum sidecar mismatch: {sidecar_name}",
        )
    actual = {p.name for p in folder.iterdir()}
    check(
        len(expected) == 6 and actual == (expected | set(sidecars)),
        "Missing or unexpected release files",
    )
    return rel


def gh(*args):
    return subprocess.run(
        ["gh", "release", *args, "--repo", REPO],
        check=True,
        capture_output=True,
        text=True,
    ).stdout


def publish(tag, confirmation, previous):
    check(TAG_RE.fullmatch(tag), "Invalid tag")
    info = json.loads(gh("view", tag, "--json", "isDraft,isPrerelease,tagName"))
    check(
        info["tagName"] == tag and info["isDraft"] and not info["isPrerelease"],
        "Select a stable draft",
    )
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        gh("download", tag, "--dir", temp)
        rel = verify(folder, tag, confirmation)
        # Require the same base that the signer used for this release.
        latest = [
            x["tagName"]
            for x in json.loads(
                gh(
                    "list",
                    "--exclude-drafts",
                    "--exclude-pre-releases",
                    "--limit",
                    "100",
                    "--json",
                    "isLatest,tagName",
                )
            )
            if x["isLatest"]
        ]
        check(
            latest == ([previous] if previous else []),
            "Latest release changed; rebuild against the latest release manifest",
        )
        if previous:
            check(TAG_RE.fullmatch(previous), "Invalid previous tag")
            prior_info = json.loads(gh("view", previous, "--json", "assets"))
            prior_assets = {a["name"] for a in prior_info.get("assets", [])}
            if "release.json" in prior_assets:
                gh(
                    "download",
                    previous,
                    "--dir",
                    str(folder / "prior"),
                    "--pattern",
                    "release.json",
                )
                old = json.loads((folder / "prior/release.json").read_bytes())
                check(
                    is_pos_int(old.get("generation"))
                    and old["generation"] < rel["generation"],
                    "Stale generation",
                )
                check(
                    parse_version(rel["version"]) > parse_version(old.get("version")),
                    "Host version must increase",
                )
            else:
                # Legacy pre-manifest releases (e.g. v2.0.4) have no release.json.
                check(
                    parse_version(rel["version"])
                    > parse_version(previous.removeprefix("v")),
                    "Host version must increase above legacy release tag",
                )
        print(gh("edit", tag, "--draft=false", "--latest"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag")
    parser.add_argument("confirmation")
    parser.add_argument("--previous", default="")
    command = parser.add_mutually_exclusive_group(required=True)
    command.add_argument("--check", type=Path)
    command.add_argument("--publish-draft", action="store_true")
    args = parser.parse_args()
    if args.check:
        verify(args.check, args.tag, args.confirmation)
        print("Host release assets verified")
    else:
        publish(args.tag, args.confirmation, args.previous)
