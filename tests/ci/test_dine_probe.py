"""Reproduce the two guest binaries without touching the checkout or building Rust."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


@unittest.skipUnless(sys.platform == "linux", "The selection job uses Linux GNU binutils")
class DineProbeTests(unittest.TestCase):
    def test_probe_matches_sources(self):
        with tempfile.TemporaryDirectory() as work:
            dest = Path(work) / "programs/dine"
            dest.mkdir(parents=True)
            for name in ("probe.s", "build.sh"):
                shutil.copyfile(ROOT / "programs/dine" / name, dest / name)
            subprocess.run(["sh", "programs/dine/build.sh"], cwd=work, check=True, timeout=30)
            for path in ("programs/dine/DINE.COM", "images/probe.img"):
                with self.subTest(path=path):
                    actual = (Path(work) / path).read_bytes()
                    self.assertTrue(actual, path)
                    if path.endswith(".img"):
                        self.assertEqual(len(actual), 1474560)
                        self.assertEqual(actual[510:512], b"\x55\xaa")
                    self.assertTrue(actual == (ROOT / path).read_bytes(),
                                    f"Rebuild {path} with sh programs/dine/build.sh")
