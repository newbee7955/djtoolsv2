"""Check a stable 2.x package or an archived Preview 12–14 release before exercising it on the isolated desktop."""

import json
import re
import sys
from hashlib import sha256
from pathlib import Path
from zipfile import ZipFile


def digest(data):
    return sha256(data).hexdigest()


def unpack_manifest(data, plugin, version, gpui):
    assert data[:8] == b"DJNATV01"
    offset = 76 + int.from_bytes(data[8:12], "little")
    manifest = json.loads(data[76:offset])
    app = manifest["app"]
    assert app["id"] == plugin and app["version"] == version
    minimum = (
        "2.2.2" if plugin == "dev-toys" and version in ("2.10.1", "2.10.2") else "2.2.0"
    )
    assert app["runtime"]["api"] == 2 and app["runtime"]["min"] == minimum
    assert app["icon"] == plugin and app["keywords"]
    assets = {}
    for item in manifest["items"]:
        length = item["length"]
        name = item["file"]
        assert name not in assets
        assert name in ("app.exe", "view.dll") or re.fullmatch(
            r"[a-z0-9-]+-[0-9.]+\.djp(?:\.sig)?", name
        )
        if (
            plugin == "settings"
            and name == "view.dll"
            and version.startswith(("2.8.", "2.9.", "2.10."))
        ):
            view = data[offset : offset + length]
            assert "视频分析需要支持图片的模型".encode() in view
            assert "「视频分析」「助手」为预留场景".encode() not in view
        if plugin == "image-editor" and name == "view.dll":
            view = data[offset : offset + length]
            if version in ("2.7.0", "2.7.1"):
                assert "ms-screenclip:".encode("utf-16-le") in view
            else:
                assert b"SIMULATED-" not in view
                assert "截取显示器内容失败".encode() in view and b"BitBlt" in view
                assert "ms-screenclip:".encode("utf-16-le") not in view
        assets[name] = digest(data[offset : offset + length])
        assert assets[name] == item["digest"]
        offset += length
    assert offset == len(data) and "app.exe" in assets
    if plugin in ("file-workspace", "dev-toys"):
        assert app["api"] == 2 and "view.dll" not in assets
    else:
        assert (
            app["api"] == 3 and "view.dll" in assets and app["runtime"]["abi"] == gpui
        )
    return assets


def validate(
    base,
    extract,
    base_only=False,
    snip=False,
    media=False,
    patch=False,
    memory=False,
    revision=False,
    r3=False,
    r4=False,
    stable=False,
):
    source = Path(__file__).resolve().parents[2]
    if stable:
        assert not any((snip, media, patch, memory, revision, r3, r4))
        media = True
    r3 = r3 or r4
    revision = revision or r3
    memory = memory or revision
    media = media or patch or memory
    suffix = "-Snip" if snip else ""
    edition = "Preview14" if memory else "Preview13" if media else "Preview12" + suffix
    if revision:
        edition += "-R4" if r4 else "-R3" if r3 else "-R2"
    elif patch:
        edition += ".1"
    if stable:
        edition = (source / "release-version.txt").read_text("ascii").strip()
        assert re.fullmatch(r"2\.\d+\.\d+", edition)
    name = "Doujiao2-" + edition
    folder = base / (edition + "-Packages")
    additions = ["remote-assist", "object-storage", "screen-recorder", "video-analyzer"]

    def version(plugin):
        if stable:
            app = json.loads((source / "plugins" / plugin / "app.json").read_bytes())
            assert app["id"] == plugin
            return app["version"]
        if r4 and plugin == "time-album":
            return "2.9.3"
        if r3 and plugin in [
            "samba-manager",
            "markdown-editor",
            "remote-assist",
            "clipboard-history",
            "video-downloader",
            "knowledge-base",
            "object-storage",
            "file-workspace",
        ]:
            return "2.9.2"
        if revision and plugin in ("time-album", "samba-manager"):
            return "2.9.1"
        if memory:
            return "2.9.0"
        if patch and plugin in (
            "remote-assist",
            "screen-recorder",
            "settings",
            "samba-manager",
        ):
            return "2.8.2"
        if media and plugin in additions + ["time-album", "samba-manager", "settings"]:
            return "2.8.0"
        return "2.7.2" if (snip or media) and plugin == "image-editor" else "2.7.0"

    path = base / (name + "-win-x64.zip")
    archive_digest = digest(path.read_bytes())
    print(path.name, path.stat().st_size, archive_digest)
    with ZipFile(path) as arc:
        plugins = [
            "knowledge-base",
            "markdown-editor",
            "settings",
            "dev-toys",
            "file-workspace",
            "video-downloader",
            "samba-manager",
            "time-album",
            "clipboard-history",
            "lan-transfer",
            "image-editor",
            "drop-shelf",
        ]
        if media:
            plugins += additions
        expected = {
            "version.txt",
            "README.md",
            "dependencies.txt",
            "dj-core.exe",
            "dj-services.exe",
            "SHA256SUMS.sig",
            "SHA256SUMS.txt",
        }
        expected.update(f"plugins/{plugin}-{version(plugin)}.djn" for plugin in plugins)
        runtime = "runtime/2.2.2/" if stable else "runtime/2.2.0/"
        (std_name,) = [
            Path(f).name
            for f in arc.namelist()
            if re.fullmatch(name + "/" + runtime + r"std-[a-f0-9]{16}\.dll", f)
        ]
        expected.update(
            runtime + value
            for value in ("dj-ui.exe", "dj_gpui_v1.dll", std_name, "ui.sig")
        )
        assert sorted(arc.namelist()) == sorted(name + "/" + f for f in expected)

        def data(f):
            return arc.read(name + "/" + f)

        index = data("SHA256SUMS.txt").decode("ascii").splitlines()
        checksums = {f: h.lower() for h, f in (line.split("  ", 1) for line in index)}
        assert len(checksums) == len(index) and set(checksums) == expected - {
            "SHA256SUMS.txt",
            "SHA256SUMS.sig",
        }
        for f, h in checksums.items():
            assert digest(data(f)) == h
        assert data("version.txt") == (
            edition.encode("ascii")
            if stable
            else b"2.0.0-preview.14"
            if memory
            else b"2.0.0-preview.13.1"
            if patch
            else b"2.0.0-preview.13"
            if media
            else b"2.0.0-preview.12"
        )
        if patch or media or snip:
            # Old archives retain their own manual. The current archive must
            # always include the guide in the working tree.
            if (
                r4
                and archive_digest
                == "7eea2a31bd3178b49342fb352908e84537d436013535699198741e69cbaf16ec"
            ):
                # GitHub R4 predates the new Setup guide. Newly built ZIPs still
                # have to include the current working tree's exact README.
                assert (
                    digest(data("README.md"))
                    == "a4bd475868dc771cea8204ab56fb9e296a5c7d59a85bbdb43279c92606a8dbcf"
                )
            elif r3 and not r4:
                assert (
                    digest(data("README.md"))
                    == "47356a5f534ca3616ec360d4c3a0fc6d03f9fd52434f8fa8865cac677577d404"
                )
            elif revision and not r3:
                assert (
                    digest(data("README.md"))
                    == "9810dcd393eadcc5d2e30ac29fc962ae81e445a29cf59cefe031f0da92869661"
                )
            else:
                guide = source if (stable or r3) else base / (name + "-win-x64") / name
                assert data("README.md") == (guide / "README.md").read_bytes()
        assert (
            data("dj-core.exe")
            == (base / ("dj-core-" + edition.lower() + ".exe")).read_bytes()
        )
        gpui = checksums[runtime + "dj_gpui_v1.dll"]
        for plugin in plugins:
            v = version(plugin)
            fresh = (folder / f"{plugin}-{v}.djn").read_bytes()
            assert fresh == data(f"plugins/{plugin}-{v}.djn")
            a = unpack_manifest(fresh, plugin, v, gpui)
            if (stable or r4) and plugin == "time-album":
                assert (
                    a["album-vision-1.2.0.djp"]
                    == "e5afec834fdc71f57fa14bea29db90725aa0b0b8ad80bed74a2d74402c507f18"
                )
                assert a["album-licenses-1.2.0.djp"]
            if base_only:
                print(plugin, len(fresh), digest(fresh))
                continue
            major, minor, patch_number = v.split(".")
            sample = f"{major}.{minor}.{int(patch_number) + 1}"
            update = (folder / f"{plugin}-{sample}.djn").read_bytes()
            b = unpack_manifest(update, plugin, sample, gpui)
            assert a.keys() == b.keys()
            for f, h in a.items():
                assert (h != b[f]) == (f in ("app.exe", "view.dll")), (plugin, f)
            print(plugin, len(fresh), len(update), digest(update))
        print("unpacked", sum(f.file_size for f in arc.infolist()), "bytes")
        extract.mkdir(parents=True, exist_ok=False)
        arc.extractall(extract)
        for f, h in checksums.items():
            assert digest((extract / name / f).read_bytes()) == h
        print(
            f"{len(expected)} ZIP files, {len(checksums)} hashes, {len(plugins)} base packages"
            + ("" if base_only else " plus all upgrades")
            + " PASS"
        )


if __name__ == "__main__":
    validate(
        Path(sys.argv[1]),
        Path(sys.argv[2]),
        "--base-only" in sys.argv[3:],
        "--snip" in sys.argv[3:],
        "--media" in sys.argv[3:],
        "--patch" in sys.argv[3:],
        "--memory" in sys.argv[3:],
        "--r2" in sys.argv[3:],
        "--r3" in sys.argv[3:],
        "--r4" in sys.argv[3:],
        "--stable" in sys.argv[3:],
    )
