"""Verify the original Windows 95 DINE.DRV NE builder and DINE.INF generator."""
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "programs" / "win95" / "dine_drv" / "build_dine_drv.py"
sys.path.insert(0, str(SCRIPT.parent))
import build_dine_drv as drv


class DineDrvTests(unittest.TestCase):
    def test_builds_valid_ne_for_all_sizes_bpps_and_modes(self):
        for size in drv.SIZES:
            width, height = (int(p) for p in size.split("x"))
            for bpp in drv.BPPS:
                for accel in (False, True):
                    with self.subTest(size=size, bpp=bpp, accel=accel):
                        data = drv.build_ne_driver(width, height, bpp, accel)
                        info = drv.check_ne(data)
                        self.assertEqual(info["modules"], ["KERNEL", "DIBENG"])
                        self.assertIn(1, info["entries"])     # BitBlt
                        self.assertIn(4, info["entries"])     # Disable
                        self.assertIn(5, info["entries"])     # Enable
                        self.assertIn(31, info["entries"])    # ReEnable
                        self.assertIn(105, info["entries"])   # WEP
                        self.assertIn(700, info["entries"])   # ValidateMode
                        self.assertEqual(info["resident_names"][0], "DINE")
                        # Deterministic output.
                        self.assertEqual(data, drv.build_ne_driver(width, height, bpp, accel))
                        # DGROUP mode parameters match request.
                        s2_start, s2_len, _, _ = info["segments"][1]
                        dg = data[s2_start:s2_start + s2_len]
                        dx, dy, dpi, dbpp, dmode, dpitch, daccel = struct.unpack_from("<7H", dg, 0)
                        self.assertEqual((dx, dy, dpi, dbpp), (width, height, 96, bpp))
                        self.assertEqual(dmode, drv.VBE_MODES[(width, height, bpp)])
                        self.assertEqual(dpitch, width * (bpp // 8))
                        self.assertEqual(daccel, int(accel))

    def test_accelerated_driver_includes_dine_mmio_opcodes_and_fallback(self):
        base = drv.build_ne_driver(1024, 768, 8, accel=False)
        accel = drv.build_ne_driver(1024, 768, 8, accel=True)
        base_info = drv.check_ne(base)
        accel_info = drv.check_ne(accel)
        s1_base = base[base_info["segments"][0][0]:base_info["segments"][0][0] + base_info["segments"][0][1]]
        s1_accel = accel[accel_info["segments"][0][0]:accel_info["segments"][0][0] + accel_info["segments"][0][1]]
        self.assertGreater(len(s1_accel), len(s1_base))
        # Accelerated code references DINE magic, PCI vendor/device, and VBE set mode 4F02h.
        self.assertIn(struct.pack("<I", drv.DINE_MAGIC), s1_accel)
        self.assertIn(struct.pack("<H", drv.DINE_PCI_VENDOR), s1_accel)
        self.assertIn(struct.pack("<H", drv.DINE_PCI_DEVICE), s1_accel)
        self.assertIn(b"\xB8\x02\x4F\xCD\x10", s1_accel)
        # Both variants still forward BitBlt to DIBENG.DIB_BitBlt.
        for info in (base_info, accel_info):
            names = [name for _, mod, name, _ in info["relocs"] if mod == "DIBENG"]
            self.assertIn("DIB_BitBlt", names)
            self.assertIn("DIB_Enable", names)
            self.assertIn("DIB_Disable", names)

    def test_inf_uses_crlf_and_advertises_synthetic_pci_id(self):
        raw = drv.render_inf(800, 600, 16, True)
        self.assertIn(b"\r\n", raw)
        text = raw.decode("ascii")
        self.assertIn('signature="$CHICAGO$"', text)
        self.assertIn("PCI\\VEN_FFFE&DEV_5049", text)
        self.assertIn("PCI\\CC_0300", text)
        self.assertIn('HKR,DEFAULT,Mode,,"16,800,600"', text)
        self.assertIn("HKR,DEFAULT,drv,,dine.drv", text)
        self.assertIn('HKR,DEFAULT,vdd,,"*vdd,*vflatd"', text)

    def test_cli_writes_and_validates_kit(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "kit"
            subprocess.run(
                [sys.executable, str(SCRIPT), "--output-dir", str(out), "--size", "640x480", "--bpp", "32"],
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue((out / "dine.drv").is_file())
            self.assertTrue((out / "dine.inf").is_file())
            check = subprocess.run(
                [sys.executable, str(SCRIPT), "--check-ne", str(out / "dine.drv")],
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertIn("OK:", check.stdout)
