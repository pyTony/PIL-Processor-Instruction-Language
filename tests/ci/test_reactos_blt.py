import platform
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

KIT = Path(__file__).resolve().parents[2] / "programs" / "reactos"


class ReactOSBlit(unittest.TestCase):
    @unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                         and shutil.which("gcc"), "requires x86-64 Linux GCC")
    def test_rep_and_fallback(self):
        with tempfile.TemporaryDirectory() as work:
            exe = Path(work) / "blit"
            cc = ["gcc", "-O2", "-Wall", "-Wextra", "-Werror", str(KIT / "test_blt.c")]
            subprocess.run(cc + ["-m32", "-ffreestanding", "-c", "-o", str(exe) + ".o"], check=True)
            subprocess.run(cc + ["-o", str(exe)], check=True)
            subprocess.run([str(exe)], check=True, timeout=10)
