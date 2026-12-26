"""Exercise a newly extracted signed distribution using only disposable profiles."""

import argparse
import json
import os
import secrets
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path


class Recovery(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="dj-recovery-")
        self.addCleanup(scratch.cleanup)
        self.temp = Path(scratch.name)
        self.env = dict(os.environ, TEMP=scratch.name, TMP=scratch.name)
        for key in ("APPDATA", "LOCALAPPDATA"):
            folder = self.temp / key
            folder.mkdir()
            self.env[key] = str(folder)
        self.profile = "perf-" + secrets.token_hex(6)
        self.root = (
            self.temp / "LOCALAPPDATA/Doujiao2/profiles" / self.profile / "native-v1"
        )
        self.index = self.root / "apps.json"

    def call(self, *args, core=None, ok=True):
        core = core or self.offline
        run = subprocess.run(
            [core, "--batch", "--profile", self.profile, *args],
            env=self.env,
            cwd=core.parent,
            creationflags=subprocess.CREATE_NO_WINDOW,
            timeout=120,
            capture_output=True,
        )
        self.assertEqual(
            run.returncode,
            0 if ok else 1,
            (args, run.stderr.decode("utf8", "replace")),
        )
        return run.stdout

    def test_interrupted_first_install(self):
        packages = []
        for path in (self.offline.parent / "plugins").glob("*.djn"):
            with path.open("rb") as f:
                header = f.read(76)
                self.assertEqual(header[:8], b"DJNATV01")
                size = int.from_bytes(header[8:12], "little")
                self.assertLessEqual(size, 65536)
                app = json.loads(f.read(size))["app"]
                self.assertRegex(app["id"], r"^[a-z][a-z0-9-]{0,59}$")
                self.assertRegex(app["version"], r"^[0-9]+\.[0-9]+\.[0-9]+$")
                self.assertEqual(path.name, f"{app['id']}-{app['version']}.djn")
                packages.append((app["order"], app["id"], app["version"]))
        self.assertEqual(len(packages), 16)
        # Block one successive destination on each retry, including the last.
        for _, app, version in sorted(packages):
            conflict = self.root / "apps" / app / version
            conflict.mkdir(parents=True)
            self.call("--init", ok=False)
            conflict.rmdir()
            self.assertFalse(self.index.exists(), app)
        self.call("--init")
        self.assertEqual(
            set(json.loads(self.index.read_bytes())), {p[1] for p in packages}
        )
        self.call("--verify")
        self.call("--uninstall", "markdown-editor")
        self.call("--disable", "dev-toys")
        self.call("--init")
        installed = json.loads(self.index.read_bytes())
        self.assertNotIn("markdown-editor", installed)
        self.assertFalse(installed["dev-toys"]["enabled"])

    def test_settings_repair(self):
        self.call("--init")
        before = self.index.read_bytes()
        version = json.loads(before)["settings"]["current"]["version"]
        view = self.root / "apps/settings" / version / "view.dll"
        original = view.read_bytes()
        view.unlink()
        self.call("--init")
        self.assertTrue(view.is_file(), "settings was not restored")
        self.assertEqual(view.read_bytes(), original)
        view.write_bytes(b"damaged")
        package = self.offline.parent / "plugins" / f"settings-{version}.djn"
        self.call("--install", package)
        self.assertEqual(view.read_bytes(), original)
        self.assertEqual(self.index.read_bytes(), before)
        self.call("--verify")
        self.call("--install", package, ok=False)

    def test_offline_ignores_leftover_catalog(self):
        base = self.temp / "offline"
        shutil.copytree(self.offline.parent, base)
        core = base / "dj-core.exe"
        for name in ("plugins.json", "plugins.sig"):
            (base / name).write_bytes(b"stale")
            self.call("--init", core=core)
            self.assertEqual(len(json.loads(self.index.read_bytes())), 16)
            self.assertIsNone(json.loads(self.call("--list-online", core=core)))
        (base / "plugins.json").unlink()
        self.call("--init", core=core)
        self.assertEqual((base / "plugins.sig").read_bytes(), b"stale")
        (base / "SHA256SUMS.sig").write_bytes(b"broken")
        self.call("--init", core=core, ok=False)

    def test_online_requires_signed_catalog(self):
        if self.online is None:
            self.skipTest("supply --online for the signed online distribution")
        base = self.temp / "online"
        shutil.copytree(self.online.parent, base)
        core = base / "dj-core.exe"
        self.call("--init", core=core)
        self.assertEqual(json.loads(self.index.read_bytes()), {})
        for name in ("plugins.json", "plugins.sig"):
            path = base / name
            data = path.read_bytes()
            path.write_bytes(b"broken")
            self.call("--init", core=core, ok=False)
            path.unlink()
            self.call("--init", core=core, ok=False)
            path.write_bytes(data)
        (base / "plugins.json").unlink()
        (base / "plugins.sig").unlink()
        self.call("--init", core=core, ok=False)
        self.call("--list-online", core=core, ok=False)
        self.assertEqual(json.loads(self.index.read_bytes()), {})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("offline", type=Path)
    parser.add_argument("--online", type=Path)
    args = parser.parse_args()
    Recovery.offline = args.offline.resolve(strict=True)
    Recovery.online = args.online.resolve(strict=True) if args.online else None
    unittest.main(argv=[__file__], verbosity=2)
