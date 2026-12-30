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
                        # Expected per-bpp DGROUP fields (GDIINFO & DIBENGINE).
                        horz_mm, vert_mm, pdev_size, num_colors, pal_regs, pal_res, color_res, de_flags = (
                            struct.unpack_from("<8H", dg, drv.DG_HORZ_MM)
                        )
                        (img_size,) = struct.unpack_from("<I", dg, drv.DG_IMG_SIZE)
                        vdd_off, vdd_seg, vm_handle, num_pens = struct.unpack_from("<4H", dg, drv.DG_VDD_OFF)
                        self.assertEqual((horz_mm, vert_mm), (round(width * 25.4 / 96), round(height * 25.4 / 96)))
                        self.assertEqual(img_size, dpitch * height)
                        self.assertEqual((vdd_off, vdd_seg, vm_handle), (0, 0, 0))
                        if bpp == 8:
                            self.assertEqual(pdev_size, 0x458)
                            self.assertEqual((num_colors, num_pens), (20, 16))
                            self.assertEqual((pal_regs, pal_res, color_res), (256, 20, 18))
                            self.assertEqual(de_flags, 0x8003)
                        elif bpp == 16:
                            self.assertEqual(pdev_size, 0x64)
                            self.assertEqual((num_colors, num_pens), (0xFFFF, 0xFFFF))
                            self.assertEqual((pal_regs, pal_res, color_res), (0, 0, 0))
                            self.assertEqual(de_flags, 0x8041)
                        else:
                            self.assertEqual(pdev_size, 0x58)
                            self.assertEqual((num_colors, num_pens), (0xFFFF, 0xFFFF))
                            self.assertEqual((pal_regs, pal_res, color_res), (0, 0, 0))
                            self.assertEqual(de_flags, 0x8001)
                        self.assertTrue(de_flags & drv.DE_VRAM)
                        self.assertTrue(de_flags & drv.DE_MINIDRIVER)
                        self.assertEqual(bool(de_flags & drv.DE_PALETTIZED), bpp == 8)
                        self.assertEqual(bool(de_flags & drv.DE_FIVE6FIVE), bpp == 16)
                        self.assertEqual(len(dg), drv.DG_DISPINFO + drv.DG_DISPINFO_ALLOC)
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
        # 3 in Enable (DG_PITCH, DG_SCR_X, DG_SCR_Y) + 2 in RefreshModeFromVDD (DG_SCR_X, DG_SCR_Y).
        self.assertEqual(s1_base.count(b"\x66\x0F\xB7\x06"), 5)
        accel_info = drv.check_ne(accel)
        s1_accel = accel[accel_info["segments"][0][0]:accel_info["segments"][0][0] + accel_info["segments"][0][1]]
        for modrm_disp in (b"\x46\x22", b"\x5E\x20", b"\x46\x16", b"\x5E\x14", b"\x46\x1A", b"\x5E\x18"):
            self.assertIn(b"\x66\x0F\xB7" + modrm_disp, s1_accel)

    def test_vdd_multimode_and_color_depth_opcodes(self):
        base = drv.build_ne_driver(1024, 768, 8, accel=False)
        accel = drv.build_ne_driver(1024, 768, 8, accel=True)
        for data in (base, accel):
            info = drv.check_ne(data)
            s1_start, s1_len, _, _ = info["segments"][0]
            s1 = data[s1_start:s1_start + s1_len]
            # VDD discovery and display-config / mode-change notifications.
            self.assertIn(b"\xB8\x83\x16\xCD\x2F", s1)                 # INT 2Fh AX=1683h
            self.assertIn(b"\xB8\x84\x16\xBB\x0A\x00\xCD\x2F", s1)     # INT 2Fh AX=1684h BX=000Ah
            self.assertIn(b"\x66\xB8\x85\x00\x00\x00", s1)             # VDD_GET_DISPLAY_CONFIG
            self.assertIn(b"\x66\xB9\x32\x00\x00\x00", s1)             # sizeof(DISPLAYINFO) = 0x32
            self.assertIn(b"\xB8\x86\x00", s1)                         # VDD_PRE_MODE_CHANGE
            self.assertIn(b"\xB8\x87\x00", s1)                         # VDD_POST_MODE_CHANGE
            self.assertIn(b"\xFF\x1E" + struct.pack("<H", drv.DG_VDD_OFF), s1)
            # C1_DIBENGINE | C1_REINIT_ABLE (0x0090) and dpNumBrushes = 0xFFFF.
            self.assertIn(b"\x26\x81\x4D\x5E" + struct.pack("<H", drv.C1_DIBENGINE | drv.C1_REINIT_ABLE), s1)
            self.assertIn(b"\x26\xC7\x45\x10\xFF\xFF", s1)
            # All three color-depth PDEVICE sizes and 8/16-bpp BITMAPINFOHEADER encodings.
            for pdev_size in (0x0458, 0x0064, 0x0058):
                self.assertIn(
                    b"\xC7\x06" + struct.pack("<H", drv.DG_PDEV_SIZE) + struct.pack("<H", pdev_size),
                    s1,
                )
            self.assertIn(b"\x66\x26\xC7\x45\x50" + struct.pack("<I", 256), s1)
            self.assertIn(b"\x66\x26\xC7\x45\x40" + struct.pack("<I", 3), s1)
            for mask in (0x0000F800, 0x000007E0, 0x0000001F):
                self.assertIn(struct.pack("<I", mask), s1)
        # Accelerated BitBlt encodes WHITENESS fill values for 32/16/8 bpp.
        accel_info = drv.check_ne(accel)
        s1_accel = accel[accel_info["segments"][0][0]:accel_info["segments"][0][0] + accel_info["segments"][0][1]]
        for white in (0x00FFFFFF, 0x0000FFFF, 0x000000FF):
            self.assertIn(b"\x66\xB8" + struct.pack("<I", white), s1_accel)

    def test_stage3_video_overlay_control_escapes(self):
        base = drv.build_ne_driver(1024, 768, 8, accel=False)
        accel = drv.build_ne_driver(1024, 768, 8, accel=True)
        base_info = drv.check_ne(base)
        accel_info = drv.check_ne(accel)
        self.assertEqual(accel_info["resident_names"][3], "CONTROL")
        self.assertEqual(base_info["resident_names"][3], "CONTROL")
        s1_base = base[base_info["segments"][0][0]:base_info["segments"][0][0] + base_info["segments"][0][1]]
        s1_accel = accel[accel_info["segments"][0][0]:accel_info["segments"][0][0] + accel_info["segments"][0][1]]
        # Both import DIBENG.3 for fallback; only accelerated build carries the overlay escape handler.
        self.assertIn(drv.DIB_CONTROL, {r[3] for r in base_info["relocs"] if r[1] == drv.NE_RELOC_IMPORTORD and r[2] == "DIBENG"})
        self.assertIn(drv.DIB_CONTROL, {r[3] for r in accel_info["relocs"] if r[1] == drv.NE_RELOC_IMPORTORD and r[2] == "DIBENG"})
        self.assertNotIn(b"\xF3\x67\x66\xA5", s1_base)
        self.assertIn(b"\xF3\x67\x66\xA5", s1_accel)                 # rep a32 movsd VRAM upload
        self.assertIn(b"\x3D" + struct.pack("<H", drv.ESC_QUERYESCSUPPORT), s1_accel)
        for esc in (
            drv.DINE_ESC_QUERY_OVERLAY,
            drv.DINE_ESC_UPLOAD_VRAM,
            drv.DINE_ESC_SET_OVERLAY,
            drv.DINE_ESC_CLEAR_OVERLAY,
        ):
            self.assertIn(b"\x3D" + struct.pack("<H", esc), s1_accel)
        for mmio_off in (
            drv.DINE_MMIO_OV_SRC_OFF,
            drv.DINE_MMIO_OV_SRC_WH,
            drv.DINE_MMIO_OV_DST_XY,
            drv.DINE_MMIO_OV_DST_WH,
            drv.DINE_MMIO_OV_FORMAT,
        ):
            self.assertIn(b"\x66\x26\xA3" + struct.pack("<H", mmio_off), s1_accel)
        self.assertIn(
            b"\x66\x26\xC7\x06" + struct.pack("<H", drv.DINE_MMIO_DOORBELL) + struct.pack("<I", drv.DINE_OP_SET_OVERLAY),
            s1_accel,
        )
        self.assertIn(
            b"\x66\x26\xC7\x06" + struct.pack("<H", drv.DINE_MMIO_DOORBELL) + struct.pack("<I", drv.DINE_OP_CLEAR_OVERLAY),
            s1_accel,
        )
        self.assertIn(b"\xCA\x0E\x00", s1_accel)                     # Control retf 14
        # Overlay base reserves the off-screen top 1 MiB (0x00300000) and upload rejects < DG_IMG_SIZE.
        self.assertIn(struct.pack("<I", drv.DINE_OVERLAY_VRAM_MIN), s1_accel)
        self.assertIn(b"\x66\x39\xDF", s1_accel)                     # cmp edi, ebx
