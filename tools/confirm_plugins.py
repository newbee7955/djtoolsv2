"""Check the exact release payload approved by its signer, locally or on a draft."""

import argparse
import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path

REPO = "newbee7955/djtools-plugins"


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def verify(folder, tag, confirmation):
    data = (folder / "plugins.json").read_bytes()
    sig = (folder / "plugins.sig").read_bytes()
    check(
        len(data) <= 524288
        and len(sig) == 64
        and hashlib.sha256(data + sig).hexdigest() == confirmation,
        "Wrong signed index",
    )
    cat = json.loads(data)
    expected = {"plugins.json", "plugins.sig"}
    for entry in cat["plugins"]:
        app = entry["app"]
        if entry["release"] != tag:
            continue
        name = f"{app['id']}-{app['version']}.zip"
        check(
            re.fullmatch(r"[a-z][a-z0-9-]*-2\.\d+\.\d+\.zip", name)
            and name not in expected,
            "Unexpected plugin name",
        )
        expected.add(name)
        file = folder / name
        with file.open("rb") as f:
            check(
                file.stat().st_size == entry["size"]
                and hashlib.file_digest(f, "sha256").hexdigest() == entry["sha256"],
                "Wrong ZIP: " + name,
            )
    check(
        len(expected) > 2 and {p.name for p in folder.iterdir()} == expected,
        "Missing or unexpected release files",
    )
    return cat


def gh(*args):
    return subprocess.run(
        ["gh", "release", *args, "--repo", REPO],
        check=True,
        capture_output=True,
        text=True,
    ).stdout


def publish(tag, confirmation, previous):
    check(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,99}", tag), "Invalid tag")
    info = json.loads(gh("view", tag, "--json", "isDraft,isPrerelease,tagName"))
    check(
        info["tagName"] == tag and info["isDraft"] and not info["isPrerelease"],
        "Select a stable draft",
    )
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        gh("download", tag, "--dir", temp)
        cat = verify(folder, tag, confirmation)
        # Require the same base that the signer used for this incremental release.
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
            "Latest release changed; rebuild against the latest index",
        )
        if previous:
            check(
                re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,99}", previous),
                "Invalid previous tag",
            )
            gh(
                "download",
                previous,
                "--dir",
                str(folder / "prior"),
                "--pattern",
                "plugins.json",
            )
            old = json.loads((folder / "prior/plugins.json").read_bytes())
            check(old["generation"] < cat["generation"], "Stale generation")
            entries = {p["app"]["id"]: p for p in cat["plugins"]}
            for item in old["plugins"]:
                new = entries[item["app"]["id"]]
                check(
                    new == item or new["release"] == tag,
                    "Unexpected change to a previous release",
                )
        else:
            check(
                all(o["release"] == tag for o in cat["plugins"]),
                "First release must include every plugin",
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
        print("Release assets verified")
    else:
        publish(args.tag, args.confirmation, args.previous)
