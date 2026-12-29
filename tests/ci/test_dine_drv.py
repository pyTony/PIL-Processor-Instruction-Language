"""Verify the original Windows 95/98 DINE.DRV NE builder and DINE.INF generator."""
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
                        self.assertEqual(info["resident_names"][0], "DISPLAY")
                        # Exact Windows 95/98 display driver export ordinals.
                        self.assertEqual(info["resident_names"][101], "INQUIRE")
                        self.assertEqual(info["resident_names"][102], "SETCURSOR")
                        self.assertEqual(info["resident_names"][103], "MOVECURSOR")
                        self.assertEqual(info["resident_names"][104], "CHECKCURSOR")
                        self.assertEqual(info["resident_names"][105], "WEP")
                        self.assertEqual(info["resident_names"][450], "GETDRIVERRESOURCEID")
                        self.assertEqual(info["resident_names"][500], "USERREPAINTDISABLE")
                        self.assertEqual(info["resident_names"][700], "VALIDATEMODE")
                        for ord_num in range(1, 32):
                            self.assertIn(ord_num, info["entries"])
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
                        # Expected DIBENGINE flags at DG_DE_FLAGS.
                        (de_flags,) = struct.unpack_from("<H", dg, drv.DG_DE_FLAGS)
                        self.assertTrue(de_flags & drv.DE_VRAM)
                        self.assertTrue(de_flags & drv.DE_MINIDRIVER)
                        self.assertEqual(bool(de_flags & drv.DE_PALETTIZED), bpp == 8)
                        self.assertEqual(bool(de_flags & drv.DE_FIVE6FIVE), bpp == 16)
                        # Must carry DGROUP selector fixups and DIBENG ordinal imports.
                        internal = [r for r in info["relocs"] if r[1] == drv.NE_RELOC_INTERNALREF]
                        ord_imports = {r[3] for r in info["relocs"] if r[1] == drv.NE_RELOC_IMPORTORD and r[2] == "DIBENG"}
                        self.assertTrue(internal)
                        self.assertIn(drv.DIB_ENABLE, ord_imports)
                        self.assertIn(drv.DIB_DISABLE, ord_imports)
                        self.assertIn(drv.DIB_BITBLT, ord_imports)
                        self.assertIn(drv.DIB_BEGINACCESS, ord_imports)
                        self.assertIn(drv.DIB_ENDACCESS, ord_imports)
                        self.assertIn(drv.DIB_SETPALETTEEXT, ord_imports)
                        self.assertIn(drv.DIB_SETCURSOREXT, ord_imports)
                        # Standard Win95 OEMBIN display resources (#1, #2, FONTS).
                        oembin = info["resources"]["OEMBIN"]
                        self.assertIn(1, oembin)
                        self.assertIn(2, oembin)
                        self.assertIn("FONTS", oembin)

    def test_stage2d_opcodes_dpmi_palette_reenable_and_dine_mmio(self):
        base = drv.build_ne_driver(1024, 768, 8, accel=False)
        accel = drv.build_ne_driver(1024, 768, 8, accel=True)
        base_info = drv.check_ne(base)
        accel_info = drv.check_ne(accel)
        s1_base = base[base_info["segments"][0][0]:base_info["segments"][0][0] + base_info["segments"][0][1]]
        s1_accel = accel[accel_info["segments"][0][0]:accel_info["segments"][0][0] + accel_info["segments"][0][1]]
        self.assertGreater(len(s1_accel), len(s1_base))
        # Both variants map LFB via DPMI 0800h, set VBE mode 4F02h, and program DAC 3C8h/3C9h.
        # They also guard CreateIC (wStyle & 0x8000), Disable primary PDEVICE, and null DG_PDEV_SEG in *Ext wrappers.
        for s1 in (s1_base, s1_accel):
            self.assertIn(b"\xB8\x00\x08\xCD\x31", s1)
            self.assertIn(b"\xB8\x02\x4F\xCD\x10", s1)
            self.assertIn(b"\xBA\xC8\x03", s1)
            self.assertIn(b"\xCA\x08\x00", s1)  # ReEnable retf 8
            self.assertIn(b"\xF6\x46\x13\x80", s1)  # test byte [bp+19], 0x80 (CreateIC)
            self.assertIn(b"\x3B\x06" + struct.pack("<H", drv.DG_PDEV_OFF), s1)
            self.assertIn(b"\x3B\x06" + struct.pack("<H", drv.DG_PDEV_SEG), s1)
            self.assertIn(b"\x83\x3E" + struct.pack("<H", drv.DG_PDEV_SEG) + b"\x00", s1)
        # Accelerated code references DPMI 0300h PCI probe, DINE magic, deFlags (+0x1C) VRAM (0x8000),
        # and FB_ACCESS_CURSOR (0x08) for DIB_BeginAccess/DIB_EndAccess.
        self.assertIn(b"\xB8\x00\x03\xBB\x1A\x00", s1_accel)
        self.assertIn(struct.pack("<I", drv.DINE_MAGIC), s1_accel)
        self.assertIn(struct.pack("<H", drv.DINE_PCI_VENDOR), s1_accel)
        self.assertIn(struct.pack("<H", drv.DINE_PCI_DEVICE), s1_accel)
        self.assertIn(b"\x26\xF7\x45\x1C\x00\x80", s1_accel)
        self.assertEqual(s1_accel.count(b"\x6A\x08"), 2)
        # OEMBIN resource flags match standard Win16 display resources (#1=0x1070, #2/FONTS=0x1030).
        oembin = accel_info["resources"]["OEMBIN"]
        self.assertEqual(oembin[1][2], 0x1070)
        self.assertEqual(oembin[2][2], 0x1030)
        self.assertEqual(oembin["FONTS"][2], 0x1030)

    def test_inf_uses_crlf_and_advertises_synthetic_pci_id(self):
        raw = drv.render_inf(800, 600, 16, True)
        self.assertIn(b"\r\n", raw)
        text = raw.decode("ascii")
        self.assertIn('signature="$CHICAGO$"', text)
        self.assertIn("DriverVer=12/29/2026,1.3.0.0", text)
        self.assertIn("VESA/VBE Display Driver", text)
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

    def test_movzx_operands_use_32bit_66_prefix(self):
        base = drv.build_ne_driver(1024, 768, 8, accel=False)
        accel = drv.build_ne_driver(1024, 768, 8, accel=True)
        for label, data in (("base", base), ("accel", accel)):
            info = drv.check_ne(data)
            s1_start, s1_len, _, _ = info["segments"][0]
            s1 = data[s1_start:s1_start + s1_len]
            pos = 0
            while True:
                idx = s1.find(b"\x0F\xB7", pos)
                if idx == -1:
                    break
                self.assertGreater(idx, 0, f"{label}: unprefixed MOVZX at offset 0")
                self.assertEqual(s1[idx - 1], 0x66, f"{label}: unprefixed 16-bit MOVZX at offset {idx:#x}")
                pos = idx + 2
        base_info = drv.check_ne(base)
        s1_base = base[base_info["segments"][0][0]:base_info["segments"][0][0] + base_info["segments"][0][1]]
        self.assertEqual(s1_base.count(b"\x66\x0F\xB7\x06"), 3)
        accel_info = drv.check_ne(accel)
        s1_accel = accel[accel_info["segments"][0][0]:accel_info["segments"][0][0] + accel_info["segments"][0][1]]
        for modrm_disp in (b"\x46\x22", b"\x5E\x20", b"\x46\x16", b"\x5E\x14", b"\x46\x1A", b"\x5E\x18"):
            self.assertIn(b"\x66\x0F\xB7" + modrm_disp, s1_accel)
