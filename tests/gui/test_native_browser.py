"""Include the standalone host proxy in frontend CI on both desktop hosts."""
from pathlib import Path
import shutil
import subprocess
import unittest


class NativeBrowserTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("cargo"), "Cargo is required to build the optional proxy")
    def test_native_protocol(self):
        crate = Path(__file__).resolve().parents[2] / "programs" / "local_browser" / "native"
        subprocess.run(["cargo", "test", "--locked", "--bin", "pil-browser"], cwd=crate, check=True)
