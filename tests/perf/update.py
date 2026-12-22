"""Signed release staging and safe switch, confined to a disposable profile."""

import os
import subprocess
import sys
from hashlib import sha256
from pathlib import Path
from zipfile import ZipFile

from run import JobDirectory, demo, find, wait
from tabs import pid, ping


def test(core, pack, key):
    # Use the exact signed binaries, changing only the synthetic version file.
    source = core.parent
    with JobDirectory(prefix="dj-update-test-") as temp:
        root = Path(temp)
        files = [
            p
            for p in sorted(source.rglob("*"))
            if p.is_file()
            and p.name not in {"SHA256SUMS.txt", "SHA256SUMS.sig", "version.txt"}
        ]
        hashes = {
            p.relative_to(source).as_posix(): sha256(p.read_bytes()).hexdigest()
            for p in files
        }

        def generate(name, version, fault=None):
            hashes["version.txt"] = sha256(version).hexdigest()
            sums = "".join(
                f"{checksum}  {path}\r\n" for path, checksum in hashes.items()
            ).encode("ascii")
            manifest, sig = root / "SHA256SUMS.txt", root / "SHA256SUMS.sig"
            manifest.write_bytes(sums)
            subprocess.run([pack, key, "--release", manifest, sig], check=True)
            signature = sig.read_bytes()
            prefix = "Doujiao2-Test/"
            with ZipFile(root / name, "w") as z:
                z.writestr(prefix + "version.txt", version)
                z.writestr(prefix + sig.name, signature)
                z.writestr(
                    prefix + manifest.name, sums + (b"\n" if fault == "index" else b"")
                )
                for p in files:
                    target = prefix + p.relative_to(source).as_posix()
                    if fault == "binary" and p.name == "dj-core.exe":
                        z.writestr(target, b"altered")
                    else:
                        z.write(p, target)

        release = (source / "version.txt").read_bytes().strip()
        # A fourth numeric component is invalid for stable SemVer releases.
        if b"-" in release:
            higher = release.split(b"-", 1)[0]
        else:
            base, patch = release.rsplit(b".", 1)
            higher = base + b"." + str(int(patch) + 1).encode("ascii")
        generate("same.zip", release)
        generate("damaged.zip", higher, "binary")
        generate("altered-index.zip", higher, "index")
        generate("next.zip", higher)
        subprocess.run(
            [
                "cargo",
                "test",
                "--release",
                "--locked",
                "--offline",
                "-p",
                "dj-plugin-service",
                "--lib",
                "--no-default-features",
                "--features",
                "settings",
                "stage_update_fixture",
                "--",
                "--ignored",
            ],
            # This test launches the controller through Cargo, outside dj-core.
            # Supply the same version and path a packaged host would pass, even
            # when testing a ZIP different from the current checkout.
            env=dict(
                os.environ,
                DJ_TEST_UPDATE_ROOT=str(root),
                DOUJIAO_HOST=str(core),
                DOUJIAO_HOST_VERSION=release.decode("ascii"),
            ),
            check=True,
        )
        staged = root / "staged"
        for name, digest in hashes.items():
            assert sha256((staged / name).read_bytes()).hexdigest() == digest, name

        def switch(start, job, data, profile, win, original, samples):
            def services():
                return find(f"Doujiao2.Native.{profile}.system-services", None)

            wait(services, "old background process", 40)
            old, before = pid(win()), pid(services())
            start("--after-exit", application=staged / "dj-core.exe")
            wait(
                lambda: win() and pid(win()) not in (0, old),
                "old manager did not exit",
                90,
            )
            wait(
                lambda: services() and pid(services()) not in (0, before),
                "new service did not start",
                40,
            )
            ping(win())
            assert (data / "documents/文档 000.md").is_file()
            assert sha256(original.read_bytes()).hexdigest() == hashes["dj-core.exe"]
            print(
                "signed staging, same-version and integrity rejection, clean handover, retained profile PASS"
            )

        demo(core, [], scenario=switch)


if __name__ == "__main__":
    test(*(Path(p).resolve(strict=True) for p in sys.argv[1:4]))
