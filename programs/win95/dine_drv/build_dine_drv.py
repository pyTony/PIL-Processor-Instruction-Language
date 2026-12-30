#!/usr/bin/env python3
"""Build an original 16-bit NE Windows 95/98 DIBENG display driver kit (DINE.DRV + DINE.INF).

Pure Python 3.10+ standard library; produces identical bytes on Windows and Linux.
No proprietary driver binaries or external assemblers are used.

Modes:
  --passthrough  Stage 2a baseline: initializes VBE linear framebuffer, GDIINFO,
                 DIBENGINE, palette and cursor wrappers, queries Windows VDD
                 for the active resolution/color depth (VDD_GET_DISPLAY_CONFIG),
                 supports live ReEnable switching (C1_REINIT_ABLE), and forwards
                 all GDI drawing entry points directly to DIBENG.DLL.
  (default)      Stage 2d: also probes the Dine ABI 1.3 MMIO command aperture
                 (E1000000h) and accelerates VRAM solid fills (BLACKNESS,
                 WHITENESS) and VRAM-to-VRAM SRCCOPY BitBlt calls with
                 DIB_BeginAccess/DIB_EndAccess cursor exclusion, falling back
                 immediately to DIB_BitBlt for everything else.

Validation:
  --check-ne PATH  Structurally parse and validate a generated NE display driver.
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass
from pathlib import Path
import struct
import sys

VBE_MODES: dict[tuple[int, int, int], int] = {
    (640, 480, 8): 0x101,
    (800, 600, 8): 0x103,
    (1024, 768, 8): 0x105,
    (640, 480, 16): 0x111,
    (800, 600, 16): 0x114,
    (1024, 768, 16): 0x117,
    (640, 480, 32): 0x121,
    (800, 600, 32): 0x122,
    (1024, 768, 32): 0x123,
}

SIZES = ("640x480", "800x600", "1024x768")
BPPS = (8, 16, 32)

# Pass-through Windows 95/98 display driver exports mapped to exact DIBENG ordinals.
DIBENG_THUNKS: list[tuple[int, str, int]] = [
    (2, "COLORINFO", 2),
    (6, "ENUMDFONTS", 6),
    (7, "ENUMOBJ", 7),
    (8, "OUTPUT", 8),
    (9, "PIXEL", 9),
    (10, "REALIZEOBJECT", 10),
    (11, "STRBLT", 11),
    (12, "SCANLR", 12),
    (14, "EXTTEXTOUT", 14),
    (15, "GETCHARWIDTH", 15),
    (16, "DEVICEBITMAP", 16),
    (17, "FASTBORDER", 17),
    (18, "SETATTRIBUTE", 18),
    (19, "DIBBLT", 19),
    (20, "CREATEDIBITMAP", 20),
    (21, "DIBTODEVICE", 21),
    (27, "STRETCHBLT", 27),
    (28, "STRETCHDIBITS", 28),
    (29, "SELECTBITMAP", 29),
    (30, "BITMAPBITS", 30),
    (101, "INQUIRE", 101),
]

# Exported symbol names for resident name table.
EXPORT_NAMES: dict[int, str] = {
    1: "BITBLT",
    3: "CONTROL",
    4: "DISABLE",
    5: "ENABLE",
    13: "DEVICEMODE",
    22: "SETPALETTE",
    23: "GETPALETTE",
    24: "SETPALETTETRANSLATE",
    25: "GETPALETTETRANSLATE",
    26: "UPDATECOLORS",
    31: "REENABLE",
    101: "INQUIRE",
    102: "SETCURSOR",
    103: "MOVECURSOR",
    104: "CHECKCURSOR",
    105: "WEP",
    450: "GETDRIVERRESOURCEID",
    500: "USERREPAINTDISABLE",
    700: "VALIDATEMODE",
}
for _ord, _name, _ in DIBENG_THUNKS:
    EXPORT_NAMES[_ord] = _name

# NE segment flags
NE_SEG_DATA = 0x0001
NE_SEG_PRELOAD = 0x0040
NE_SEG_ERONLY = 0x0080
NE_SEG_RELOCINFO = 0x0100
NE_SEG_IOPL3 = 0x0C00

# NE relocation constants
NE_RELOC_SELECTOR = 0x02      # 16-bit segment selector
NE_RELOC_PTR = 0x03           # 32-bit seg:off pointer
NE_RELOC_INTERNALREF = 0x00   # Internal segment reference (param1=seg_num, param2=off)
NE_RELOC_IMPORTORD = 0x01     # Imported by module index + ordinal
NE_RELOC_IMPORTNAME = 0x02    # Imported by module index + imported-names offset

# Dine ABI 1.3 and VBE constants
VBE_LFB_BASE = 0xE0000000
VBE_LFB_SIZE = 0x00400000
# Largest visible mode is 1024x768x32 = 3 MiB; reserve top 1 MiB for overlays.
DINE_OVERLAY_VRAM_MIN = 0x00300000
DINE_PCI_VENDOR = 0xFFFE
DINE_PCI_DEVICE = 0x5049
DINE_MAGIC = 0x454E4944  # "DINE"
DINE_MMIO_DEFAULT = 0xE1000000
DINE_MMIO_SIZE = 0x1000
DINE_MMIO_STATUS = 0x0C
DINE_MMIO_DST_XY = 0x30
DINE_MMIO_WH = 0x34
DINE_MMIO_SRC_XY = 0x38
DINE_MMIO_COLOR = 0x3C
DINE_MMIO_DOORBELL = 0x40
DINE_MMIO_OV_SRC_OFF = 0x44
DINE_MMIO_OV_SRC_WH = 0x48
DINE_MMIO_OV_DST_XY = 0x4C
DINE_MMIO_OV_DST_WH = 0x50
DINE_MMIO_OV_FORMAT = 0x54
DINE_OP_FILL_RECT = 1
DINE_OP_COPY_RECT = 2
DINE_OP_SET_OVERLAY = 3
DINE_OP_CLEAR_OVERLAY = 4
DINE_FEAT_OVERLAY = 0x20

# Display Control (ExtEscape) selectors for Stage 3 video overlay.
ESC_QUERYESCSUPPORT = 0x0008
DINE_ESC_QUERY_OVERLAY = 0x5049
DINE_ESC_UPLOAD_VRAM = 0x504A
DINE_ESC_SET_OVERLAY = 0x504B
DINE_ESC_CLEAR_OVERLAY = 0x504C

# DIBENG ordinals (verified against Windows 95 DIBENG.DLL)
DIB_BITBLT = 1
DIB_CONTROL = 3
DIB_DISABLE = 4
DIB_ENABLE = 5
DIB_SETCURSOREXT = 102
DIB_MOVECURSOREXT = 103
DIB_CHECKCURSOREXT = 104
DIB_BEGINACCESS = 105
DIB_ENDACCESS = 106
DIB_UPDATECOLORSEXT = 404
DIB_SETPALETTEEXT = 405
DIB_GETPALETTEEXT = 406
DIB_SETPALETTETRANSLATEEXT = 407
DIB_GETPALETTETRANSLATEEXT = 408

# DIBENGINE flags (deFlags at offset 0x1C)
DE_MINIDRIVER = 0x0001
DE_PALETTIZED = 0x0002
DE_BUSY = 0x0010
DE_FIVE6FIVE = 0x0040
DE_VRAM = 0x8000

# DIB_BeginAccess / DIB_EndAccess flags
FB_ACCESS_CURSOR = 0x0008

# GDIINFO constants
RC_PALETTE = 0x0100
C1_DIBENGINE = 0x0010
C1_REINIT_ABLE = 0x0080

# Windows 95/98 Mini-VDD protected-mode API constants (ddk/minivdd.h)
VDD_ID = 0x000A
VDD_GET_DISPLAY_CONFIG = 0x0085
VDD_PRE_MODE_CHANGE = 0x0086
VDD_POST_MODE_CHANGE = 0x0087
DISPINFO_SIZE = 0x32
DI_BPP_NOT_VALID = 0x0008
DI_RES_NOT_VALID = 0x0010
DI_DPI_NOT_VALID = 0x0020


@dataclass(frozen=True)
class Reloc:
    addr_type: int
    reloc_type: int
    seg_offset: int
    param1: int
    param2: int


class Asm16:
    """Minimal, deterministic 16-bit x86 emitter for DINE.DRV."""

    def __init__(self) -> None:
        self.buf = bytearray()
        self.labels: dict[str, int] = {}
        self.fixups: list[tuple[int, str, int, bool]] = []  # (imm_pos, label, width, is_rel)
        self.relocs: list[tuple[int, int, int, int, int | str]] = []

    def tell(self) -> int:
        return len(self.buf)

    def label(self, name: str) -> None:
        if name in self.labels:
            raise ValueError(f"duplicate label: {name}")
        self.labels[name] = self.tell()

    def emit(self, *data: int) -> None:
        self.buf.extend(data)

    def bytes(self, data: bytes) -> None:
        self.buf.extend(data)

    def w(self, val: int) -> None:
        self.buf.extend(struct.pack("<H", val & 0xFFFF))

    def d(self, val: int) -> None:
        self.buf.extend(struct.pack("<I", val & 0xFFFFFFFF))

    def rel8(self, opcode: int, label: str) -> None:
        self.emit(opcode, 0)
        self.fixups.append((self.tell() - 1, label, 1, True))

    def rel16(self, prefix: bytes, label: str) -> None:
        self.bytes(prefix)
        self.w(0)
        self.fixups.append((self.tell() - 2, label, 2, True))

    def abs16(self, label: str) -> None:
        pos = self.tell()
        self.w(0)
        self.fixups.append((pos, label, 2, False))

    def load_dgroup_ds(self) -> None:
        """Load AX with DGROUP selector (NE internal ref to seg 2) and move to DS."""
        self.emit(0xB8)
        self.relocs.append((NE_RELOC_SELECTOR, NE_RELOC_INTERNALREF, self.tell(), 2, 0))
        self.w(0xFFFF)  # NE non-additive relocation chain terminator
        self.emit(0x8E, 0xD8)

    def jmp_far_ord(self, module_idx: int, ordinal: int) -> None:
        self.emit(0xEA)
        self.relocs.append((NE_RELOC_PTR, NE_RELOC_IMPORTORD, self.tell(), module_idx, ordinal))
        self.w(0xFFFF)
        self.w(0x0000)

    def call_far_ord(self, module_idx: int, ordinal: int) -> None:
        self.emit(0x9A)
        self.relocs.append((NE_RELOC_PTR, NE_RELOC_IMPORTORD, self.tell(), module_idx, ordinal))
        self.w(0xFFFF)
        self.w(0x0000)

    def finalize(self) -> bytes:
        for pos, name, width, is_rel in self.fixups:
            if name not in self.labels:
                raise ValueError(f"undefined label: {name}")
            target = self.labels[name]
            if not is_rel:
                struct.pack_into("<H", self.buf, pos, target & 0xFFFF)
                continue
            next_ip = pos + width
            delta = target - next_ip
            if width == 1:
                if not -128 <= delta <= 127:
                    raise ValueError(f"rel8 branch to {name} out of range: {delta}")
                self.buf[pos] = delta & 0xFF
            elif width == 2:
                if not -32768 <= delta <= 32767:
                    raise ValueError(f"rel16 branch to {name} out of range: {delta}")
                struct.pack_into("<h", self.buf, pos, delta)
            else:
                raise ValueError(f"bad fixup width: {width}")
        return bytes(self.buf)


# DGROUP offsets (keep 0x00..0x1B stable for existing tooling/tests).
DG_SCR_X = 0x00        # u16
DG_SCR_Y = 0x02        # u16
DG_DPI = 0x04          # u16
DG_BPP = 0x06          # u16
DG_VBE_MODE = 0x08     # u16
DG_PITCH = 0x0A        # u16
DG_ACCEL = 0x0C        # u16 (0=passthrough, 1=dine 1.3 mmio)
DG_LFB_SEL = 0x0E      # u16
DG_MMIO_SEL = 0x10     # u16
DG_PCI_BDF = 0x12      # u16
DG_FEATURES = 0x14     # u32
DG_MMIO_BASE = 0x18    # u32
DG_PDEV_OFF = 0x1C     # u16
DG_PDEV_SEG = 0x1E     # u16
DG_HORZ_MM = 0x20      # u16
DG_VERT_MM = 0x22      # u16
DG_PDEV_SIZE = 0x24    # u16
DG_NUM_COLORS = 0x26   # u16
DG_PAL_REGS = 0x28     # u16
DG_PAL_RES = 0x2A      # u16
DG_COLOR_RES = 0x2C    # u16
DG_DE_FLAGS = 0x2E     # u16
DG_IMG_SIZE = 0x30     # u32
DG_RMCS = 0x34         # 50 bytes (DPMI real-mode call structure)
DG_RMCS_SIZE = 0x32
DG_MODE_TABLE = 0x66   # 9 entries * 8 bytes + 2-byte zero terminator
DG_VDD_OFF = 0xB0      # u16 (VDD protected-mode entry offset)
DG_VDD_SEG = 0xB2      # u16 (VDD protected-mode entry selector)
DG_VM_HANDLE = 0xB4    # u16 (System VM handle from INT 2Fh AX=1683h)
DG_NUM_PENS = 0xB6     # u16 (16 for 8bpp, 0xFFFF for direct color)
DG_DISPINFO = 0xB8     # 64 bytes zeroed (DISPLAYINFO is 0x32 bytes)
DG_DISPINFO_ALLOC = 64


def build_dgroup(width: int, height: int, bpp: int, accel: bool) -> bytes:
    mode = VBE_MODES[(width, height, bpp)]
    pitch = width * (bpp // 8)
    horz_mm = round(width * 25.4 / 96)
    vert_mm = round(height * 25.4 / 96)
    extra_bmi = 1024 if bpp == 8 else (12 if bpp == 16 else 0)
    pdev_size = 0x30 + 0x28 + extra_bmi
    num_colors = 20 if bpp == 8 else 0xFFFF
    num_pens = 16 if bpp == 8 else 0xFFFF
    pal_regs = 256 if bpp == 8 else 0
    pal_res = 20 if bpp == 8 else 0
    color_res = 18 if bpp == 8 else 0
    de_flags = DE_VRAM | DE_MINIDRIVER | (DE_PALETTIZED if bpp == 8 else 0) | (DE_FIVE6FIVE if bpp == 16 else 0)
    img_size = pitch * height

    data = bytearray()
    data.extend(struct.pack("<10H", width, height, 96, bpp, mode, pitch, int(accel), 0, 0, 0))
    data.extend(struct.pack("<II", 0, 0))
    data.extend(struct.pack(
        "<10H",
        0, 0,
        horz_mm, vert_mm,
        pdev_size, num_colors,
        pal_regs, pal_res,
        color_res, de_flags,
    ))
    data.extend(struct.pack("<I", img_size))
    data.extend(bytes(DG_RMCS_SIZE))
    assert len(data) == DG_MODE_TABLE
    for (mw, mh, mb), mm in sorted(VBE_MODES.items(), key=lambda item: item[1]):
        data.extend(struct.pack("<4H", mw, mh, mb, mm))
    data.extend(b"\x00\x00")
    assert len(data) == DG_VDD_OFF
    data.extend(struct.pack("<4H", 0, 0, 0, num_pens))
    data.extend(bytes(DG_DISPINFO_ALLOC))
    return bytes(data)


def emit_code(accel: bool) -> tuple[bytes, dict[int, int], list[tuple[int, int, int, int, int | str]]]:
    """Emit segment 1 (_TEXT). Returns (code_bytes, ordinal_offsets, relocs)."""
    a = Asm16()
    exports: dict[int, int] = {}

    # 1) LibMain at offset 0x0000 (module CS:IP entry point): return AX=1.
    a.label("LibMain")
    a.emit(0xB8, 0x01, 0x00)  # mov ax, 1
    a.emit(0xCB)              # retf

    # 2) WEP (ordinal 105): Pascal word arg, return AX=1.
    exports[105] = a.tell()
    a.label("WEP")
    a.emit(0xB8, 0x01, 0x00)  # mov ax, 1
    a.emit(0xCA, 0x02, 0x00)  # retf 2

    # 3) DeviceMode (ordinal 13): return 1 (no extra dialog).
    exports[13] = a.tell()
    a.label("DeviceMode")
    a.emit(0xB8, 0x01, 0x00)  # mov ax, 1
    a.emit(0xCA, 0x0C, 0x00)  # retf 12

    # 4) BeginAccess / EndAccess stored in DIBENGINE +0x24/+0x28.
    #    Forward directly to DIBENG so Pascal stack cleanup and cursor exclusion run.
    a.label("BeginAccess")
    a.jmp_far_ord(2, DIB_BEGINACCESS)
    a.label("EndAccess")
    a.jmp_far_ord(2, DIB_ENDACCESS)

    # 5) DpmiMapSelector near helper:
    #    In: DS=DGROUP, EBX=physical base, ECX=byte size, DH=ext access rights byte (CH for AX=0009h).
    #    Out: AX=selector or 0 on failure. Clobbers AX,BX,CX,DX,SI,DI,EAX,EBX,ECX,EDX.
    a.label("DpmiMapSelector")
    a.emit(0x56, 0x57)                    # push si, di
    a.emit(0x66, 0x51)                    # push ecx (save byte size)
    a.emit(0x52)                          # push dx (save ext rights in DH)
    # INT 31h AX=0800h: BX:CX = phys, SI:DI = size -> BX:CX = linear
    a.emit(0x66, 0x89, 0xC8)              # mov eax, ecx
    a.emit(0x89, 0xCF)                    # mov di, cx (size lo)
    a.emit(0x66, 0xC1, 0xE8, 0x10)        # shr eax, 16
    a.emit(0x89, 0xC6)                    # mov si, ax (size hi)
    a.emit(0x89, 0xD9)                    # mov cx, bx (phys lo)
    a.emit(0x66, 0xC1, 0xEB, 0x10)        # shr ebx, 16 (phys hi in BX)
    a.emit(0xB8, 0x00, 0x08)              # mov ax, 0x0800
    a.emit(0xCD, 0x31)                    # int 0x31
    a.rel16(b"\x0F\x82", "dpmi_fail_pop") # jc dpmi_fail_pop
    # Save linear BX:CX on stack while allocating descriptor.
    a.emit(0x53, 0x51)                    # push bx (lin hi), push cx (lin lo)
    a.emit(0xB8, 0x00, 0x00)              # mov ax, 0x0000 (Alloc LDT desc)
    a.emit(0xB9, 0x01, 0x00)              # mov cx, 1
    a.emit(0xCD, 0x31)                    # int 0x31
    a.emit(0x5A, 0x59)                    # pop dx (lin lo), pop cx (lin hi)
    a.rel16(b"\x0F\x82", "dpmi_fail_pop") # jc dpmi_fail_pop
    a.emit(0x89, 0xC3)                    # mov bx, ax (selector)
    a.emit(0x53)                          # push bx (save selector)
    # AX=0007h: Set Segment Base (BX=sel, CX:DX=linear)
    a.emit(0xB8, 0x07, 0x00)              # mov ax, 0x0007
    a.emit(0xCD, 0x31)                    # int 0x31
    a.rel8(0x72, "dpmi_free_sel")
    # Stack now: [sp]=sel, [sp+2]=dx(rights), [sp+4]=ecx(size), [sp+8]=di, [sp+10]=si
    a.emit(0x5B)                          # pop bx (sel)
    a.emit(0x5A)                          # pop dx (rights in DH)
    a.emit(0x66, 0x58)                    # pop eax (size)
    a.emit(0x53, 0x52)                    # push bx, push dx
    a.emit(0x66, 0x48)                    # dec eax (limit = size - 1)
    a.emit(0x89, 0xC2)                    # mov dx, ax (limit lo)
    a.emit(0x66, 0xC1, 0xE8, 0x10)        # shr eax, 16
    a.emit(0x89, 0xC1)                    # mov cx, ax (limit hi)
    # AX=0008h: Set Segment Limit (BX=sel, CX:DX=limit)
    a.emit(0xB8, 0x08, 0x00)              # mov ax, 0x0008
    a.emit(0xCD, 0x31)                    # int 0x31
    a.rel8(0x72, "dpmi_free_after_size")
    # AX=0009h: Set Access Rights (BX=sel, CL=0xF2 data R/W DPL3, CH=ext rights)
    a.emit(0x5A)                          # pop dx (rights in DH)
    a.emit(0x88, 0xF5)                    # mov ch, dh
    a.emit(0xB1, 0xF2)                    # mov cl, 0xF2
    a.emit(0x5B)                          # pop bx (sel)
    a.emit(0x53)                          # push bx
    a.emit(0xB8, 0x09, 0x00)              # mov ax, 0x0009
    a.emit(0xCD, 0x31)                    # int 0x31
    a.rel8(0x72, "dpmi_free_only")
    a.emit(0x58)                          # pop ax (return selector)
    a.emit(0x5F, 0x5E)                    # pop di, si
    a.emit(0xC3)                          # ret
    a.label("dpmi_free_after_size")
    a.emit(0x5A)                          # pop dx
    a.label("dpmi_free_only")
    a.emit(0x5B)                          # pop bx
    a.emit(0xB8, 0x01, 0x00)              # mov ax, 0x0001 (Free LDT desc)
    a.emit(0xCD, 0x31)
    a.emit(0x31, 0xC0)                    # xor ax, ax
    a.emit(0x5F, 0x5E)                    # pop di, si
    a.emit(0xC3)
    a.label("dpmi_free_sel")
    a.emit(0x5B)                          # pop bx
    a.emit(0xB8, 0x01, 0x00)
    a.emit(0xCD, 0x31)
    a.label("dpmi_fail_pop")
    a.emit(0x5A)                          # pop dx
    a.emit(0x66, 0x59)                    # pop ecx
    a.emit(0x31, 0xC0)                    # xor ax, ax
    a.emit(0x5F, 0x5E)                    # pop di, si
    a.emit(0xC3)

    # 6) CallRmInt1A near helper: DS=DGROUP, RMCS already populated.
    #    Clears flags/SS/SP, invokes DPMI AX=0300h BL=1Ah.
    #    Returns CF=0 on success, CF=1 if DPMI call or RM interrupt returned CF=1.
    a.label("CallRmInt1A")
    a.emit(0x06, 0x53, 0x51, 0x57)        # push es, bx, cx, di
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x20); a.w(0)  # RMCS.flags = 0
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x2E); a.w(0)  # RMCS.SP = 0
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x30); a.w(0)  # RMCS.SS = 0
    a.emit(0x1E, 0x07)                    # push ds; pop es
    a.emit(0xBF); a.w(DG_RMCS)            # mov di, DG_RMCS
    a.emit(0xB8, 0x00, 0x03)              # mov ax, 0x0300
    a.emit(0xBB, 0x1A, 0x00)              # mov bx, 0x001A (INT 1Ah)
    a.emit(0x31, 0xC9)                    # xor cx, cx
    a.emit(0xCD, 0x31)                    # int 0x31
    a.rel8(0x72, "rm1a_cf")
    a.emit(0xF6, 0x06); a.w(DG_RMCS + 0x20); a.emit(0x01)  # test RMCS.flags, 1
    a.rel8(0x75, "rm1a_cf")
    a.emit(0xF8)                          # clc
    a.rel8(0xEB, "rm1a_done")
    a.label("rm1a_cf")
    a.emit(0xF9)                          # stc
    a.label("rm1a_done")
    a.emit(0x5F, 0x59, 0x5B, 0x07)        # pop di, cx, bx, es
    a.emit(0xC3)                          # ret

    # 7) ProbeDinePci near helper (uses DPMI INT 31h AX=0300h to call real-mode PCI BIOS).
    #    Expects DS=DGROUP. Returns AX=1 if Dine ABI 1.3 MMIO base found, else 0.
    a.label("ProbeDinePci")
    a.emit(0x53, 0x51, 0x52, 0x56, 0x57, 0x06)  # push bx,cx,dx,si,di,es
    a.emit(0x66, 0x50, 0x66, 0x51)        # push eax, ecx
    # Zero RMCS (50 bytes).
    a.emit(0x1E, 0x07)                    # push ds; pop es
    a.emit(0xBF); a.w(DG_RMCS)
    a.emit(0xB9); a.w(DG_RMCS_SIZE // 2)
    a.emit(0x31, 0xC0)
    a.emit(0xF3, 0xAB)                    # rep stosw
    # B101h: PCI BIOS installation check.
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x1C); a.w(0xB101)
    a.rel16(b"\xE8", "CallRmInt1A")
    a.rel16(b"\x0F\x82", "probe_fail")
    a.emit(0x66, 0x81, 0x3E); a.w(DG_RMCS + 0x14); a.d(0x20494350)  # RMCS.EDX == 'PCI '
    a.rel16(b"\x0F\x85", "probe_fail")
    # B102h: Find PCI device FFFE:5049 (index 0).
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x1C); a.w(0xB102)
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x14); a.w(DINE_PCI_VENDOR)
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x18); a.w(DINE_PCI_DEVICE)
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x04); a.w(0)
    a.rel16(b"\xE8", "CallRmInt1A")
    a.rel16(b"\x0F\x82", "probe_fail")
    a.emit(0xA1); a.w(DG_RMCS + 0x10)     # mov ax, RMCS.BX (BDF)
    a.emit(0xA3); a.w(DG_PCI_BDF)
    # B10Ah: Read cap pointer at config offset 0x34.
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x1C); a.w(0xB10A)
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x00); a.w(0x0034)
    a.rel16(b"\xE8", "CallRmInt1A")
    a.rel16(b"\x0F\x82", "probe_fail")
    a.emit(0x8B, 0x1E); a.w(DG_RMCS + 0x18)  # mov bx, RMCS.CX
    a.emit(0x81, 0xE3, 0xFC, 0x00)        # and bx, 0x00FC
    a.emit(0x83, 0xFB, 0x40)              # cmp bx, 0x40
    a.rel16(b"\x0F\x82", "probe_fail")
    a.emit(0x89, 0xDE)                    # mov si, bx (cap base)
    # Read cap header at SI -> check ID 09h.
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x1C); a.w(0xB10A)
    a.emit(0x89, 0x36); a.w(DG_RMCS + 0x00)
    a.rel16(b"\xE8", "CallRmInt1A")
    a.rel16(b"\x0F\x82", "probe_fail")
    a.emit(0x80, 0x3E); a.w(DG_RMCS + 0x18); a.emit(0x09)
    a.rel16(b"\x0F\x85", "probe_fail")
    # Read signature at SI+4 -> check 'DINE'.
    a.emit(0x89, 0xF0); a.emit(0x83, 0xC0, 0x04)
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x1C); a.w(0xB10A)
    a.emit(0xA3); a.w(DG_RMCS + 0x00)
    a.rel16(b"\xE8", "CallRmInt1A")
    a.rel16(b"\x0F\x82", "probe_fail")
    a.emit(0x66, 0x81, 0x3E); a.w(DG_RMCS + 0x18); a.d(DINE_MAGIC)
    a.rel16(b"\x0F\x85", "probe_fail")
    # Read features at SI+0x0C -> check bit 4 (MMIO aperture).
    a.emit(0x89, 0xF0); a.emit(0x83, 0xC0, 0x0C)
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x1C); a.w(0xB10A)
    a.emit(0xA3); a.w(DG_RMCS + 0x00)
    a.rel16(b"\xE8", "CallRmInt1A")
    a.rel16(b"\x0F\x82", "probe_fail")
    a.emit(0x66, 0x8B, 0x0E); a.w(DG_RMCS + 0x18)
    a.emit(0x66, 0x89, 0x0E); a.w(DG_FEATURES)
    a.emit(0xF6, 0xC1, 0x10)              # test cl, 0x10
    a.rel16(b"\x0F\x84", "probe_fail")
    # Read MMIO base at SI+0x3C.
    a.emit(0x89, 0xF0); a.emit(0x83, 0xC0, 0x3C)
    a.emit(0xC7, 0x06); a.w(DG_RMCS + 0x1C); a.w(0xB10A)
    a.emit(0xA3); a.w(DG_RMCS + 0x00)
    a.rel16(b"\xE8", "CallRmInt1A")
    a.rel16(b"\x0F\x82", "probe_fail")
    a.emit(0x66, 0x8B, 0x0E); a.w(DG_RMCS + 0x18)
    a.emit(0x66, 0x09, 0xC9)              # test ecx, ecx
    a.rel16(b"\x0F\x84", "probe_fail")
    a.emit(0x66, 0x89, 0x0E); a.w(DG_MMIO_BASE)
    a.emit(0x66, 0x59, 0x66, 0x58)        # pop ecx, eax
    a.emit(0x07, 0x5F, 0x5E, 0x5A, 0x59, 0x5B)
    a.emit(0xB8, 0x01, 0x00)              # mov ax, 1
    a.emit(0xC3)
    a.label("probe_fail")
    a.emit(0x66, 0x59, 0x66, 0x58)
    a.emit(0x07, 0x5F, 0x5E, 0x5A, 0x59, 0x5B)
    a.emit(0x31, 0xC0)                    # xor ax, ax
    a.emit(0xC3)

    # 7b) EnsureVdd near helper: DS=DGROUP.
    #     Queries System VM handle (INT 2Fh AX=1683h) and VDD PM entry point
    #     (INT 2Fh AX=1684h, BX=000Ah) once and caches them in DGROUP.
    a.label("EnsureVdd")
    a.emit(0x83, 0x3E); a.w(DG_VDD_SEG); a.emit(0x00)
    a.rel8(0x75, "ev_ret")
    a.emit(0x50, 0x53, 0x57, 0x06)        # push ax, bx, di, es
    a.emit(0xB8, 0x83, 0x16)              # mov ax, 0x1683 (Get Current VM Handle)
    a.emit(0xCD, 0x2F)                    # int 0x2F
    a.emit(0x89, 0x1E); a.w(DG_VM_HANDLE) # mov [DG_VM_HANDLE], bx
    a.emit(0x31, 0xFF)                    # xor di, di
    a.emit(0x8E, 0xC7)                    # mov es, di
    a.emit(0xB8, 0x84, 0x16)              # mov ax, 0x1684 (Get Device Entry Point)
    a.emit(0xBB); a.w(VDD_ID)             # mov bx, VDD_ID (0x000A)
    a.emit(0xCD, 0x2F)                    # int 0x2F
    a.emit(0x8C, 0xC0, 0x09, 0xF8)        # mov ax, es; or ax, di
    a.rel8(0x74, "ev_done")
    a.emit(0x89, 0x3E); a.w(DG_VDD_OFF)   # mov [DG_VDD_OFF], di
    a.emit(0x8C, 0x06); a.w(DG_VDD_SEG)   # mov [DG_VDD_SEG], es
    a.label("ev_done")
    a.emit(0x07, 0x5F, 0x5B, 0x58)        # pop es, di, bx, ax
    a.label("ev_ret")
    a.emit(0xC3)                          # ret

    # 7c) NotifyVddModeChange near helper: DS=DGROUP, AX=VDD_PRE_MODE_CHANGE / VDD_POST_MODE_CHANGE.
    a.label("NotifyVddModeChange")
    a.emit(0x66, 0x50, 0x66, 0x53, 0x66, 0x51, 0x66, 0x52)  # push eax, ebx, ecx, edx
    a.emit(0x66, 0x56, 0x66, 0x57, 0x06, 0x55)              # push esi, edi, es, bp
    a.emit(0x83, 0x3E); a.w(DG_VDD_SEG); a.emit(0x00)
    a.rel8(0x74, "nv_done")
    a.emit(0x66, 0x0F, 0xB7, 0xC0)        # movzx eax, ax
    a.emit(0x66, 0x0F, 0xB7, 0x1E); a.w(DG_VM_HANDLE)  # movzx ebx, word [DG_VM_HANDLE]
    a.emit(0xFF, 0x1E); a.w(DG_VDD_OFF)   # call far [DG_VDD_OFF]
    a.label("nv_done")
    a.emit(0x5D, 0x07, 0x66, 0x5F, 0x66, 0x5E)              # pop bp, es, edi, esi
    a.emit(0x66, 0x5A, 0x66, 0x59, 0x66, 0x5B, 0x66, 0x58)  # pop edx, ecx, ebx, eax
    a.emit(0xC3)                          # ret

    # 7d) RefreshModeFromVDD near helper: DS=DGROUP.
    #     Calls VDD_GET_DISPLAY_CONFIG (0x85) and updates DGROUP geometry and
    #     per-bpp constants if the reported (width, height, bpp) matches DG_MODE_TABLE.
    a.label("RefreshModeFromVDD")
    a.emit(0x66, 0x50, 0x66, 0x53, 0x66, 0x51, 0x66, 0x52)  # push eax, ebx, ecx, edx
    a.emit(0x66, 0x56, 0x66, 0x57, 0x06, 0x55)              # push esi, edi, es, bp
    a.rel16(b"\xE8", "EnsureVdd")
    a.emit(0x83, 0x3E); a.w(DG_VDD_SEG); a.emit(0x00)
    a.rel16(b"\x0F\x84", "rmv_done")
    # Zero DG_DISPINFO (64 bytes = 32 words).
    a.emit(0x1E, 0x07)                    # push ds; pop es
    a.emit(0xBF); a.w(DG_DISPINFO)        # mov di, DG_DISPINFO
    a.emit(0xB9); a.w(DG_DISPINFO_ALLOC // 2)  # mov cx, 32
    a.emit(0x31, 0xC0)                    # xor ax, ax
    a.emit(0xFC, 0xF3, 0xAB)              # cld; rep stosw
    # Call VDD_GET_DISPLAY_CONFIG(EAX=0x85, EBX=vm, ECX=0x32, EDX=0, ES:EDI=DGROUP:DG_DISPINFO).
    a.emit(0x66, 0xB8); a.d(VDD_GET_DISPLAY_CONFIG)
    a.emit(0x66, 0x0F, 0xB7, 0x1E); a.w(DG_VM_HANDLE)
    a.emit(0x66, 0xB9); a.d(DISPINFO_SIZE)
    a.emit(0x66, 0x31, 0xD2)              # xor edx, edx
    a.emit(0x66, 0xBF); a.d(DG_DISPINFO)  # mov edi, DG_DISPINFO (upper 16 bits zeroed)
    a.emit(0x1E, 0x07)                    # push ds; pop es
    a.emit(0xFF, 0x1E); a.w(DG_VDD_OFF)   # call far [DG_VDD_OFF]
    a.emit(0x66, 0x85, 0xC0)              # test eax, eax
    a.rel16(b"\x0F\x85", "rmv_done")
    # Update DG_DPI if valid and non-zero.
    a.emit(0xF7, 0x06); a.w(DG_DISPINFO + 0x02); a.w(DI_DPI_NOT_VALID)
    a.rel8(0x75, "rmv_dpi_done")
    a.emit(0xA1); a.w(DG_DISPINFO + 0x1C)
    a.emit(0x85, 0xC0)
    a.rel8(0x74, "rmv_dpi_done")
    a.emit(0xA3); a.w(DG_DPI)
    a.label("rmv_dpi_done")
    # Load candidate (DX=width, AX=height), overriding with diXRes/diYRes if valid and non-zero.
    a.emit(0x8B, 0x16); a.w(DG_SCR_X)
    a.emit(0xA1); a.w(DG_SCR_Y)
    a.emit(0xF7, 0x06); a.w(DG_DISPINFO + 0x02); a.w(DI_RES_NOT_VALID)
    a.rel8(0x75, "rmv_res_done")
    a.emit(0x8B, 0x1E); a.w(DG_DISPINFO + 0x18)  # bx = diXRes
    a.emit(0x8B, 0x36); a.w(DG_DISPINFO + 0x1A)  # si = diYRes
    a.emit(0x85, 0xDB); a.rel8(0x74, "rmv_res_done")
    a.emit(0x85, 0xF6); a.rel8(0x74, "rmv_res_done")
    a.emit(0x89, 0xDA)                    # mov dx, bx
    a.emit(0x89, 0xF0)                    # mov ax, si
    a.label("rmv_res_done")
    # Load candidate CX=bpp, overriding with diBpp if valid and non-zero.
    a.emit(0x8B, 0x0E); a.w(DG_BPP)
    a.emit(0xF7, 0x06); a.w(DG_DISPINFO + 0x02); a.w(DI_BPP_NOT_VALID)
    a.rel8(0x75, "rmv_bpp_done")
    a.emit(0x0F, 0xB6, 0x1E); a.w(DG_DISPINFO + 0x1F)  # movzx bx, byte [diBpp]
    a.emit(0x85, 0xDB); a.rel8(0x74, "rmv_bpp_done")
    a.emit(0x89, 0xD9)                    # mov cx, bx
    a.label("rmv_bpp_done")
    # Scan DG_MODE_TABLE for (DX, AX, CX).
    a.emit(0xBE); a.w(DG_MODE_TABLE)
    a.label("rmv_loop")
    a.emit(0x83, 0x3C, 0x00)
    a.rel16(b"\x0F\x84", "rmv_done")
    a.emit(0x39, 0x14); a.rel8(0x75, "rmv_next")
    a.emit(0x39, 0x44, 0x02); a.rel8(0x75, "rmv_next")
    a.emit(0x39, 0x4C, 0x04); a.rel8(0x74, "rmv_match")
    a.label("rmv_next")
    a.emit(0x83, 0xC6, 0x08)
    a.rel8(0xEB, "rmv_loop")
    a.label("rmv_match")
    a.emit(0xA3); a.w(DG_SCR_Y)
    a.emit(0x89, 0x16); a.w(DG_SCR_X)
    a.emit(0x89, 0x0E); a.w(DG_BPP)
    a.emit(0x8B, 0x44, 0x06)              # mov ax, [si+6] (VBE mode)
    a.emit(0xA3); a.w(DG_VBE_MODE)
    # pitch = w * (bpp >> 3)
    a.emit(0x89, 0xCB)                    # mov bx, cx
    a.emit(0xC1, 0xEB, 0x03)              # shr bx, 3
    a.emit(0x89, 0xD0)                    # mov ax, dx
    a.emit(0xF7, 0xE3)                    # mul bx
    a.emit(0xA3); a.w(DG_PITCH)
    # DG_IMG_SIZE = (u32)pitch * (u32)h
    a.emit(0x66, 0x0F, 0xB7, 0xC0)        # movzx eax, ax
    a.emit(0x66, 0x0F, 0xB7, 0x1E); a.w(DG_SCR_Y)
    a.emit(0x66, 0xF7, 0xE3)              # mul ebx
    a.emit(0x66, 0xA3); a.w(DG_IMG_SIZE)
    # DG_HORZ_MM = (w * 254 + 480) / 960
    a.emit(0x66, 0x0F, 0xB7, 0x06); a.w(DG_SCR_X)
    a.emit(0x66, 0x69, 0xC0); a.d(254)    # imul eax, eax, 254
    a.emit(0x66, 0x05); a.d(480)          # add eax, 480
    a.emit(0x66, 0x31, 0xD2)              # xor edx, edx
    a.emit(0x66, 0xB9); a.d(960)          # mov ecx, 960
    a.emit(0x66, 0xF7, 0xF1)              # div ecx
    a.emit(0xA3); a.w(DG_HORZ_MM)
    # DG_VERT_MM = (h * 254 + 480) / 960
    a.emit(0x66, 0x0F, 0xB7, 0x06); a.w(DG_SCR_Y)
    a.emit(0x66, 0x69, 0xC0); a.d(254)    # imul eax, eax, 254
    a.emit(0x66, 0x05); a.d(480)          # add eax, 480
    a.emit(0x66, 0x31, 0xD2)              # xor edx, edx
    a.emit(0x66, 0xB9); a.d(960)          # mov ecx, 960
    a.emit(0x66, 0xF7, 0xF1)              # div ecx
    a.emit(0xA3); a.w(DG_VERT_MM)
    # Update per-bpp GDIINFO and DIBENGINE fields.
    a.emit(0x83, 0x3E); a.w(DG_BPP); a.emit(0x08)
    a.rel8(0x74, "rmv_bpp8")
    a.emit(0x83, 0x3E); a.w(DG_BPP); a.emit(0x10)
    a.rel8(0x74, "rmv_bpp16")
    # 32 bpp (XRGB8888, BI_RGB)
    a.emit(0xC7, 0x06); a.w(DG_PDEV_SIZE); a.w(0x0058)
    a.emit(0xC7, 0x06); a.w(DG_NUM_COLORS); a.w(0xFFFF)
    a.emit(0xC7, 0x06); a.w(DG_NUM_PENS); a.w(0xFFFF)
    a.emit(0xC7, 0x06); a.w(DG_PAL_REGS); a.w(0)
    a.emit(0xC7, 0x06); a.w(DG_PAL_RES); a.w(0)
    a.emit(0xC7, 0x06); a.w(DG_COLOR_RES); a.w(0)
    a.emit(0xC7, 0x06); a.w(DG_DE_FLAGS); a.w(DE_VRAM | DE_MINIDRIVER)
    a.rel8(0xEB, "rmv_done")
    a.label("rmv_bpp16")
    # 16 bpp (RGB565, BI_BITFIELDS)
    a.emit(0xC7, 0x06); a.w(DG_PDEV_SIZE); a.w(0x0064)
    a.emit(0xC7, 0x06); a.w(DG_NUM_COLORS); a.w(0xFFFF)
    a.emit(0xC7, 0x06); a.w(DG_NUM_PENS); a.w(0xFFFF)
    a.emit(0xC7, 0x06); a.w(DG_PAL_REGS); a.w(0)
    a.emit(0xC7, 0x06); a.w(DG_PAL_RES); a.w(0)
    a.emit(0xC7, 0x06); a.w(DG_COLOR_RES); a.w(0)
    a.emit(0xC7, 0x06); a.w(DG_DE_FLAGS); a.w(DE_VRAM | DE_MINIDRIVER | DE_FIVE6FIVE)
    a.rel8(0xEB, "rmv_done")
    a.label("rmv_bpp8")
    # 8 bpp (palettized, BI_RGB + 256 RGBQUADs)
    a.emit(0xC7, 0x06); a.w(DG_PDEV_SIZE); a.w(0x0458)
    a.emit(0xC7, 0x06); a.w(DG_NUM_COLORS); a.w(20)
    a.emit(0xC7, 0x06); a.w(DG_NUM_PENS); a.w(16)
    a.emit(0xC7, 0x06); a.w(DG_PAL_REGS); a.w(256)
    a.emit(0xC7, 0x06); a.w(DG_PAL_RES); a.w(20)
    a.emit(0xC7, 0x06); a.w(DG_COLOR_RES); a.w(18)
    a.emit(0xC7, 0x06); a.w(DG_DE_FLAGS); a.w(DE_VRAM | DE_MINIDRIVER | DE_PALETTIZED)
    a.label("rmv_done")
    a.emit(0x5D, 0x07, 0x66, 0x5F, 0x66, 0x5E)              # pop bp, es, edi, esi
    a.emit(0x66, 0x5A, 0x66, 0x59, 0x66, 0x5B, 0x66, 0x58)  # pop edx, ecx, ebx, eax
    a.emit(0xC3)                          # ret

    # 8) Enable (ordinal 5, Pascal 18-byte args -> retf 18):
    #    Enable(lpDestDev, wStyle, lpDeviceType, lpOutputFile, lpStuff)
    #    InquireInfo calls DIBENG.DIB_ENABLE first and patches GDIINFO.
    #    EnableDevice calls DIBENG.DIB_ENABLE first (it overwrites the first 48
    #    bytes with a dummy template when wStyle & 1 == 0), sets VBE mode and
    #    maps LFB (+ optional Dine MMIO) when primary or unmapped, then populates
    #    DIBENGINE + BITMAPINFOHEADER (+ zeroed bmiColors at 8 bpp).
    #    Calls with wStyle & 0x8000 are temporary CreateIC buffers and must not
    #    overwrite DG_PDEV_* or trigger a modeset once the LFB is mapped.
    exports[5] = a.tell()
    a.label("Enable")
    a.emit(0x55)                          # push bp
    a.emit(0x89, 0xE5)                    # mov bp, sp
    a.emit(0x1E, 0x06, 0x53, 0x51, 0x52, 0x56, 0x57)  # push ds,es,bx,cx,dx,si,di
    a.load_dgroup_ds()
    # [bp+20]=lpDestDev, [bp+18]=wStyle, [bp+14]=lpDeviceType, [bp+10]=lpOutputFile, [bp+6]=lpStuff
    a.emit(0xF6, 0x46, 0x12, 0x01)        # test byte [bp+18], 1
    a.rel16(b"\x0F\x84", "en_device")

    # --- InquireInfo: refresh mode from VDD, call DIB_ENABLE, then patch GDIINFO at lpDestDev ---
    a.rel16(b"\xE8", "RefreshModeFromVDD")
    for off in (22, 20, 18, 16, 14, 12, 10, 8, 6):
        a.emit(0xFF, 0x76, off)
    a.call_far_ord(2, DIB_ENABLE)
    a.emit(0x85, 0xC0)                    # test ax, ax
    a.rel16(b"\x0F\x84", "en_done")
    a.emit(0xC4, 0x7E, 0x14)              # les di, [bp+20]
    a.emit(0x8C, 0xC3, 0x09, 0xFB)        # mov bx, es; or bx, di
    a.rel16(b"\x0F\x84", "en_done")
    a.emit(0x50)                          # push ax (preserve DIB_ENABLE size return)
    a.emit(0x26, 0xC7, 0x05); a.w(0x0400)         # dpVersion = 0x0400
    a.emit(0x26, 0xC7, 0x45, 0x02); a.w(0x0001)   # dpTechnology = DT_RASDISPLAY
    for dg_off, gdi_off in (
        (DG_HORZ_MM, 0x04),
        (DG_VERT_MM, 0x06),
        (DG_SCR_X, 0x08),
        (DG_SCR_Y, 0x0A),
        (DG_BPP, 0x0C),
        (DG_NUM_PENS, 0x12),
        (DG_NUM_COLORS, 0x18),
        (DG_PDEV_SIZE, 0x1A),
        (DG_DPI, 0x58),
        (DG_DPI, 0x5A),
        (DG_PAL_REGS, 0x68),
        (DG_PAL_RES, 0x6A),
        (DG_COLOR_RES, 0x6C),
    ):
        a.emit(0xA1); a.w(dg_off)
        a.emit(0x26, 0x89, 0x45, gdi_off)
    a.emit(0x26, 0xC7, 0x45, 0x0E); a.w(0x0001)   # dpPlanes = 1
    a.emit(0x26, 0xC7, 0x45, 0x10); a.w(0xFFFF)   # dpNumBrushes = 0xFFFF
    a.emit(0x26, 0x81, 0x4D, 0x5E); a.w(C1_DIBENGINE | C1_REINIT_ABLE)  # dpCaps1 |= C1_DIBENGINE | C1_REINIT_ABLE
    # Set or clear RC_PALETTE in dpRaster (+0x26) based on bpp == 8.
    a.emit(0x83, 0x3E); a.w(DG_BPP); a.emit(0x08)
    a.rel8(0x75, "en_not_pal")
    a.emit(0x26, 0x81, 0x4D, 0x26); a.w(RC_PALETTE)
    a.rel8(0xEB, "en_pal_done")
    a.label("en_not_pal")
    a.emit(0x26, 0x81, 0x65, 0x26); a.w(~RC_PALETTE & 0xFFFF)
    a.label("en_pal_done")
    a.emit(0x58)                          # pop ax
    a.rel16(b"\xE9", "en_done")

    # --- EnableDevice: call DIB_ENABLE first, modeset/map if primary or unmapped, fill DIBENGINE + BMIH ---
    a.label("en_device")
    a.emit(0x8B, 0x46, 0x14)              # mov ax, [bp+20] (lpDestDev off)
    a.emit(0x8B, 0x5E, 0x16)              # mov bx, [bp+22] (lpDestDev seg)
    a.emit(0x09, 0xD8)                    # or ax, bx
    a.rel16(b"\x0F\x84", "en_fail")
    # Call DIB_ENABLE first so its dummy 48-byte template copy doesn't wipe our fields.
    for off in (22, 20, 18, 16, 14, 12, 10, 8, 6):
        a.emit(0xFF, 0x76, off)
    a.call_far_ord(2, DIB_ENABLE)
    a.emit(0x85, 0xC0)                    # test ax, ax
    a.rel16(b"\x0F\x84", "en_fail")
    # Check wStyle bit 15 (0x8000): temporary CreateIC buffer vs primary display PDEVICE.
    a.emit(0xF6, 0x46, 0x13, 0x80)        # test byte [bp+19], 0x80
    a.rel8(0x75, "en_maybe_ic")
    a.emit(0x8B, 0x46, 0x14)              # mov ax, [bp+20] (lpDestDev off)
    a.emit(0x8B, 0x5E, 0x16)              # mov bx, [bp+22] (lpDestDev seg)
    a.emit(0xA3); a.w(DG_PDEV_OFF)
    a.emit(0x89, 0x1E); a.w(DG_PDEV_SEG)
    a.rel16(b"\xE8", "RefreshModeFromVDD")
    a.rel8(0xEB, "en_modeset")
    a.label("en_maybe_ic")
    a.emit(0x83, 0x3E); a.w(DG_LFB_SEL); a.emit(0x00)
    a.rel16(b"\x0F\x85", "en_fill_pdev")
    a.label("en_modeset")
    # Set VBE linear framebuffer mode wrapped with VDD pre/post notifications.
    a.emit(0xB8); a.w(VDD_PRE_MODE_CHANGE)
    a.rel16(b"\xE8", "NotifyVddModeChange")
    a.emit(0x8B, 0x1E); a.w(DG_VBE_MODE)
    a.emit(0x81, 0xCB, 0x00, 0x40)        # or bx, 0x4000 (LFB)
    a.emit(0xB8, 0x02, 0x4F)              # mov ax, 0x4F02
    a.emit(0xCD, 0x10)                    # int 0x10
    a.emit(0x50)                          # push ax (preserve INT 10h status)
    a.emit(0xB8); a.w(VDD_POST_MODE_CHANGE)
    a.rel16(b"\xE8", "NotifyVddModeChange")
    a.emit(0x58)                          # pop ax
    a.emit(0x3D, 0x4F, 0x00)              # cmp ax, 0x004F
    a.rel16(b"\x0F\x85", "en_fail")
    # Map VBE LFB once via DPMI.
    a.emit(0x83, 0x3E); a.w(DG_LFB_SEL); a.emit(0x00)
    a.rel8(0x75, "en_lfb_ready")
    a.emit(0x66, 0xBB); a.d(VBE_LFB_BASE)
    a.emit(0x66, 0xB9); a.d(VBE_LFB_SIZE)
    a.emit(0xB6, 0xC0)                    # mov dh, 0xC0 (G=1, D/B=1)
    a.rel16(b"\xE8", "DpmiMapSelector")
    a.emit(0x85, 0xC0)
    a.rel16(b"\x0F\x84", "en_fail")
    a.emit(0xA3); a.w(DG_LFB_SEL)
    a.label("en_lfb_ready")
    # Probe & map Dine ABI 1.3 MMIO window (optional: keeps DG_MMIO_SEL=0 on failure).
    if accel:
        a.emit(0x83, 0x3E); a.w(DG_ACCEL); a.emit(0x00)
        a.rel8(0x74, "en_mmio_done")
        a.emit(0x83, 0x3E); a.w(DG_MMIO_SEL); a.emit(0x00)
        a.rel8(0x75, "en_mmio_done")
        a.rel16(b"\xE8", "ProbeDinePci")
        a.emit(0x85, 0xC0)
        a.rel8(0x74, "en_mmio_done")
        a.emit(0x66, 0x8B, 0x1E); a.w(DG_MMIO_BASE)
        a.emit(0x66, 0xB9); a.d(DINE_MMIO_SIZE)
        a.emit(0xB6, 0x40)                # mov dh, 0x40 (G=0, D/B=1)
        a.rel16(b"\xE8", "DpmiMapSelector")
        a.emit(0x85, 0xC0)
        a.rel8(0x74, "en_mmio_done")
        a.emit(0x8E, 0xC0)                # mov es, ax
        a.emit(0x66, 0x26, 0x81, 0x3E, 0x00, 0x00); a.d(DINE_MAGIC)
        a.rel8(0x75, "en_mmio_bad")
        a.emit(0xA3); a.w(DG_MMIO_SEL)
        a.rel8(0xEB, "en_mmio_done")
        a.label("en_mmio_bad")
        a.emit(0x89, 0xC3)                # mov bx, ax
        a.emit(0xB8, 0x01, 0x00)          # free LDT descriptor
        a.emit(0xCD, 0x31)
        a.label("en_mmio_done")

    # Populate DIBENGINE PDEVICE at lpDestDev.
    a.label("en_fill_pdev")
    a.emit(0xC4, 0x7E, 0x14)              # les di, [bp+20]
    a.emit(0x26, 0xC7, 0x05); a.w(0x5250)         # deType = TYPE_DIBENG
    a.emit(0xA1); a.w(DG_SCR_X); a.emit(0x26, 0x89, 0x45, 0x02)     # deWidth
    a.emit(0xA1); a.w(DG_SCR_Y); a.emit(0x26, 0x89, 0x45, 0x04)     # deHeight
    a.emit(0xA1); a.w(DG_PITCH); a.emit(0x26, 0x89, 0x45, 0x06)     # deWidthBytes
    a.emit(0x26, 0xC6, 0x45, 0x08, 0x01)          # dePlanes = 1
    a.emit(0xA0); a.w(DG_BPP); a.emit(0x26, 0x88, 0x45, 0x09)       # deBitsPixel
    a.emit(0x66, 0x31, 0xC0)              # xor eax, eax
    a.emit(0x66, 0x26, 0x89, 0x45, 0x0A)          # deReserved1 = 0
    a.emit(0x66, 0x0F, 0xB7, 0x06); a.w(DG_PITCH)       # movzx eax, word [DG_PITCH]
    a.emit(0x66, 0x26, 0x89, 0x45, 0x0E)          # deDeltaScan = pitch
    a.emit(0x66, 0x31, 0xC0)
    a.emit(0x66, 0x26, 0x89, 0x45, 0x12)          # delpPDevice = 0
    a.emit(0x66, 0x26, 0x89, 0x45, 0x16)          # deBitsOffset = 0
    a.emit(0xA1); a.w(DG_LFB_SEL); a.emit(0x26, 0x89, 0x45, 0x1A)   # deBitsSelector
    a.emit(0xA1); a.w(DG_DE_FLAGS); a.emit(0x26, 0x89, 0x45, 0x1C)  # deFlags
    a.emit(0x26, 0xC7, 0x45, 0x1E); a.w(0x0400)   # deVersion = 0x0400
    a.emit(0x8D, 0x45, 0x30)                      # lea ax, [di+0x30]
    a.emit(0x26, 0x89, 0x45, 0x20)                # deBitmapInfo.off = di+0x30
    a.emit(0x26, 0x8C, 0x45, 0x22)                # deBitmapInfo.seg = es
    a.emit(0x26, 0xC7, 0x45, 0x24); a.abs16("BeginAccess")  # deBeginAccess.off
    a.emit(0x26, 0x8C, 0x4D, 0x26)                # deBeginAccess.seg = cs
    a.emit(0x26, 0xC7, 0x45, 0x28); a.abs16("EndAccess")    # deEndAccess.off
    a.emit(0x26, 0x8C, 0x4D, 0x2A)                # deEndAccess.seg = cs
    a.emit(0x66, 0x31, 0xC0)
    a.emit(0x66, 0x26, 0x89, 0x45, 0x2C)          # deDriverReserved = 0

    # Zero 40-byte BITMAPINFOHEADER at lpDestDev + 0x30.
    a.emit(0x57)                          # push di
    a.emit(0x83, 0xC7, 0x30)              # add di, 0x30
    a.emit(0xB9, 0x14, 0x00)              # mov cx, 20 words (40 bytes)
    a.emit(0x31, 0xC0)                    # xor ax, ax
    a.emit(0xFC)                          # cld
    a.emit(0xF3, 0xAB)                    # rep stosw
    a.emit(0x5F)                          # pop di
    # Fill BITMAPINFOHEADER fields.
    a.emit(0x66, 0x26, 0xC7, 0x45, 0x30); a.d(40)                   # biSize = 40
    a.emit(0x66, 0x0F, 0xB7, 0x06); a.w(DG_SCR_X)
    a.emit(0x66, 0x26, 0x89, 0x45, 0x34)                            # biWidth
    a.emit(0x66, 0x0F, 0xB7, 0x06); a.w(DG_SCR_Y)
    a.emit(0x66, 0x26, 0x89, 0x45, 0x38)                            # biHeight (positive)
    a.emit(0x26, 0xC7, 0x45, 0x3C); a.w(1)                          # biPlanes = 1
    a.emit(0xA1); a.w(DG_BPP); a.emit(0x26, 0x89, 0x45, 0x3E)       # biBitCount
    a.emit(0x66, 0xA1); a.w(DG_IMG_SIZE)
    a.emit(0x66, 0x26, 0x89, 0x45, 0x44)                            # biSizeImage
    a.emit(0x83, 0x3E); a.w(DG_BPP); a.emit(0x08)
    a.rel8(0x75, "en_bmi_not8")
    a.emit(0x66, 0x26, 0xC7, 0x45, 0x50); a.d(256)                  # biClrUsed = 256
    # Zero 256-entry RGBQUAD bmiColors table (1024 bytes) at lpDestDev + 0x58.
    a.emit(0x57)                          # push di
    a.emit(0x83, 0xC7, 0x58)              # add di, 0x58
    a.emit(0xB9, 0x00, 0x02)              # mov cx, 512 words (1024 bytes)
    a.emit(0x31, 0xC0)                    # xor ax, ax
    a.emit(0xFC)                          # cld
    a.emit(0xF3, 0xAB)                    # rep stosw
    a.emit(0x5F)                          # pop di
    a.rel8(0xEB, "en_bmi_done")
    a.label("en_bmi_not8")
    a.emit(0x83, 0x3E); a.w(DG_BPP); a.emit(0x10)
    a.rel8(0x75, "en_bmi_done")
    a.emit(0x66, 0x26, 0xC7, 0x45, 0x40); a.d(3)                    # BI_BITFIELDS
    a.emit(0x66, 0x26, 0xC7, 0x45, 0x58); a.d(0x0000F800)           # R mask (565)
    a.emit(0x66, 0x26, 0xC7, 0x45, 0x5C); a.d(0x000007E0)           # G mask
    a.emit(0x66, 0x26, 0xC7, 0x45, 0x60); a.d(0x0000001F)           # B mask
    a.label("en_bmi_done")
    a.emit(0xB8, 0x01, 0x00)              # mov ax, 1 (success)
    a.rel8(0xEB, "en_done")
    a.label("en_fail")
    a.emit(0x31, 0xC0)                    # xor ax, ax
    a.label("en_done")
    a.emit(0x5F, 0x5E, 0x5A, 0x59, 0x5B, 0x07, 0x1F, 0x5D)
    a.emit(0xCA, 0x12, 0x00)              # retf 18

    # 9) ReEnable (ordinal 31, Pascal 8-byte args -> retf 8):
    #    ReEnable(lpPDevice, lpGDIInfo) -> calls Enable(lpGDIInfo, 1, 0,0,0) then Enable(lpPDevice, 0, 0,0,0)
    exports[31] = a.tell()
    a.label("ReEnable")
    a.emit(0x55)                          # push bp
    a.emit(0x89, 0xE5)                    # mov bp, sp
    # [bp+10]=lpPDevice, [bp+6]=lpGDIInfo
    a.emit(0xFF, 0x76, 0x08)              # push lpGDIInfo.seg
    a.emit(0xFF, 0x76, 0x06)              # push lpGDIInfo.off
    a.emit(0x6A, 0x01)                    # push 1 (InquireInfo)
    a.emit(0x66, 0x6A, 0x00)              # push dword 0
    a.emit(0x66, 0x6A, 0x00)              # push dword 0
    a.emit(0x66, 0x6A, 0x00)              # push dword 0
    a.emit(0x0E)                          # push cs
    a.rel16(b"\xE8", "Enable")            # far-style call to local Enable
    a.emit(0x85, 0xC0)
    a.rel8(0x74, "reen_done")
    a.emit(0xFF, 0x76, 0x0C)              # push lpPDevice.seg
    a.emit(0xFF, 0x76, 0x0A)              # push lpPDevice.off
    a.emit(0x6A, 0x00)                    # push 0 (EnableDevice)
    a.emit(0x66, 0x6A, 0x00)
    a.emit(0x66, 0x6A, 0x00)
    a.emit(0x66, 0x6A, 0x00)
    a.emit(0x0E)
    a.rel16(b"\xE8", "Enable")
    a.label("reen_done")
    a.emit(0x5D)
    a.emit(0xCA, 0x08, 0x00)              # retf 8

    # 10) Disable (ordinal 4): only restore VGA text mode 3 and clear DG_PDEV_*
    #     when disabling the primary screen PDEVICE (not temporary CreateIC buffers).
    exports[4] = a.tell()
    a.label("Disable")
    a.emit(0x55)                          # push bp
    a.emit(0x89, 0xE5)                    # mov bp, sp
    a.emit(0x1E, 0x50)                    # push ds, ax
    a.load_dgroup_ds()
    a.emit(0x8B, 0x46, 0x06)              # mov ax, [bp+6] (lpPDevice.off)
    a.emit(0x3B, 0x06); a.w(DG_PDEV_OFF)  # cmp ax, [DG_PDEV_OFF]
    a.rel8(0x75, "dis_chain")
    a.emit(0x8B, 0x46, 0x08)              # mov ax, [bp+8] (lpPDevice.seg)
    a.emit(0x3B, 0x06); a.w(DG_PDEV_SEG)  # cmp ax, [DG_PDEV_SEG]
    a.rel8(0x75, "dis_chain")
    a.emit(0xC7, 0x06); a.w(DG_PDEV_OFF); a.w(0)
    a.emit(0xC7, 0x06); a.w(DG_PDEV_SEG); a.w(0)
    if accel:
        a.emit(0x83, 0x3E); a.w(DG_MMIO_SEL); a.emit(0x00)
        a.rel8(0x74, "dis_ov_done")
        a.emit(0x06, 0x66, 0x50)          # push es, eax
        a.emit(0x8E, 0x06); a.w(DG_MMIO_SEL)
        a.emit(0x66, 0x26, 0xC7, 0x06); a.w(DINE_MMIO_DOORBELL); a.d(DINE_OP_CLEAR_OVERLAY)
        a.emit(0x66, 0x58, 0x07)          # pop eax, es
        a.label("dis_ov_done")
    a.emit(0xB8, 0x03, 0x00)              # mov ax, 0x0003
    a.emit(0xCD, 0x10)                    # int 0x10
    a.label("dis_chain")
    a.emit(0x58, 0x1F, 0x5D)              # pop ax, ds, bp
    a.jmp_far_ord(2, DIB_DISABLE)

    # 10b) Control (ordinal 3, Pascal 14-byte args -> retf 14):
    #      Control(lpPDevice=[bp+16], wFunction=[bp+14], lpInData=[bp+10], lpOutData=[bp+6])
    #      --passthrough: pure JMP FAR DIBENG.3.
    #      default (accel): handles Stage 3 video overlay escapes 0x5049..=0x504C
    #      and QUERYESCSUPPORT (8) for them; chains everything else to DIBENG.3.
    exports[3] = a.tell()
    a.label("Control")
    if accel:
        a.emit(0x55)                      # push bp
        a.emit(0x89, 0xE5)                # mov bp, sp
        a.emit(0x1E)                      # push ds
        a.load_dgroup_ds()
        a.emit(0x83, 0x3E); a.w(DG_ACCEL); a.emit(0x00)
        a.rel16(b"\x0F\x84", "ctl_chain")
        a.emit(0x83, 0x3E); a.w(DG_MMIO_SEL); a.emit(0x00)
        a.rel16(b"\x0F\x84", "ctl_chain")
        a.emit(0xF6, 0x06); a.w(DG_FEATURES); a.emit(DINE_FEAT_OVERLAY)
        a.rel16(b"\x0F\x84", "ctl_chain")

        a.emit(0x8B, 0x46, 0x0E)          # mov ax, [bp+14] (wFunction)
        a.emit(0x3D); a.w(ESC_QUERYESCSUPPORT)
        a.rel16(b"\x0F\x84", "ctl_query_support")
        a.emit(0x3D); a.w(DINE_ESC_QUERY_OVERLAY)
        a.rel16(b"\x0F\x84", "ctl_query_ov")
        a.emit(0x3D); a.w(DINE_ESC_UPLOAD_VRAM)
        a.rel16(b"\x0F\x84", "ctl_upload")
        a.emit(0x3D); a.w(DINE_ESC_SET_OVERLAY)
        a.rel16(b"\x0F\x84", "ctl_set_ov")
        a.emit(0x3D); a.w(DINE_ESC_CLEAR_OVERLAY)
        a.rel16(b"\x0F\x84", "ctl_clear_ov")
        a.rel16(b"\xE9", "ctl_chain")

        # QUERYESCSUPPORT (0x0008): return 1 for 0x5049..=0x504C, else chain.
        a.label("ctl_query_support")
        a.emit(0x06, 0x57)                # push es, di
        a.emit(0xC4, 0x7E, 0x0A)          # les di, [bp+10] (lpInData)
        a.emit(0x8C, 0xC0, 0x09, 0xF8)    # mov ax, es; or ax, di
        a.rel8(0x74, "ctl_qs_chain")
        a.emit(0x26, 0x8B, 0x05)          # mov ax, es:[di]
        a.emit(0x3D); a.w(DINE_ESC_QUERY_OVERLAY)
        a.rel8(0x72, "ctl_qs_chain")
        a.emit(0x3D); a.w(DINE_ESC_CLEAR_OVERLAY)
        a.rel8(0x77, "ctl_qs_chain")
        a.emit(0x5F, 0x07)                # pop di, es
        a.rel16(b"\xE9", "ctl_ok")
        a.label("ctl_qs_chain")
        a.emit(0x5F, 0x07)                # pop di, es
        a.rel16(b"\xE9", "ctl_chain")

        # DINE_ESC_QUERY_OVERLAY (0x5049): write { vram_size, free_off, features }.
        a.label("ctl_query_ov")
        a.emit(0x06, 0x57, 0x66, 0x50)    # push es, di, eax
        a.emit(0xC4, 0x7E, 0x06)          # les di, [bp+6] (lpOutData)
        a.emit(0x8C, 0xC0, 0x09, 0xF8)    # mov ax, es; or ax, di
        a.rel8(0x74, "ctl_qov_done")
        a.emit(0x66, 0x26, 0xC7, 0x05); a.d(VBE_LFB_SIZE)
        a.emit(0x66, 0xA1); a.w(DG_IMG_SIZE)
        a.emit(0x66, 0x05); a.d(0x00000FFF)
        a.emit(0x66, 0x25); a.d(0xFFFFF000)
        a.emit(0x66, 0x3D); a.d(DINE_OVERLAY_VRAM_MIN)
        a.rel8(0x73, "ctl_qov_base_ok")
        a.emit(0x66, 0xB8); a.d(DINE_OVERLAY_VRAM_MIN)
        a.label("ctl_qov_base_ok")
        a.emit(0x66, 0x26, 0x89, 0x45, 0x04)
        a.emit(0x66, 0xA1); a.w(DG_FEATURES)
        a.emit(0x66, 0x26, 0x89, 0x45, 0x08)
        a.label("ctl_qov_done")
        a.emit(0x66, 0x58, 0x5F, 0x07)    # pop eax, di, es
        a.rel16(b"\xE9", "ctl_ok")

        # DINE_ESC_UPLOAD_VRAM (0x504A):
        #   lpInData = { u32 vram_offset, u16 byte_len, u16 reserved, u8 data[byte_len] }
        a.label("ctl_upload")
        a.emit(0x06, 0x1E, 0x66, 0x56, 0x66, 0x57)              # push es, ds, esi, edi
        a.emit(0x66, 0x50, 0x66, 0x53, 0x66, 0x51, 0x66, 0x52)  # push eax, ebx, ecx, edx
        a.emit(0xA1); a.w(DG_LFB_SEL)
        a.emit(0x85, 0xC0)
        a.rel16(b"\x0F\x84", "ctl_up_fail")
        a.emit(0x8E, 0xC0)                # mov es, ax (LFB selector)
        a.emit(0x66, 0x8B, 0x1E); a.w(DG_IMG_SIZE)  # mov ebx, [DG_IMG_SIZE] (visible end)
        a.emit(0xC5, 0x76, 0x0A)          # lds si, [bp+10] (lpInData)
        a.emit(0x8C, 0xD8, 0x09, 0xF0)    # mov ax, ds; or ax, si
        a.rel8(0x74, "ctl_up_fail")
        a.emit(0x66, 0x8B, 0x3C)          # mov edi, [si+0] (vram_offset)
        a.emit(0x66, 0x39, 0xDF)          # cmp edi, ebx (must be >= DG_IMG_SIZE)
        a.rel8(0x72, "ctl_up_fail")
        a.emit(0x66, 0x81, 0xFF); a.d(VBE_LFB_SIZE)
        a.rel8(0x77, "ctl_up_fail")
        a.emit(0x66, 0x0F, 0xB7, 0x4C, 0x04)  # movzx ecx, word [si+4] (byte_len)
        a.emit(0x66, 0xB8); a.d(VBE_LFB_SIZE)
        a.emit(0x66, 0x29, 0xF8)          # sub eax, edi
        a.emit(0x66, 0x39, 0xC1)          # cmp ecx, eax
        a.rel8(0x77, "ctl_up_fail")
        a.emit(0x66, 0x0F, 0xB7, 0xF6)    # movzx esi, si
        a.emit(0x66, 0x83, 0xC6, 0x08)    # add esi, 8
        a.emit(0x66, 0x89, 0xF0)          # mov eax, esi
        a.emit(0x66, 0x01, 0xC8)          # add eax, ecx
        a.emit(0x66, 0x3D); a.d(0x00010000)
        a.rel8(0x77, "ctl_up_fail")
        a.emit(0xFC)                      # cld
        a.emit(0x66, 0x89, 0xCA)          # mov edx, ecx
        a.emit(0x66, 0xC1, 0xE9, 0x02)    # shr ecx, 2
        a.emit(0xF3, 0x67, 0x66, 0xA5)    # rep a32 movsd
        a.emit(0x66, 0x89, 0xD1)          # mov ecx, edx
        a.emit(0x66, 0x83, 0xE1, 0x03)    # and ecx, 3
        a.emit(0xF3, 0x67, 0xA4)          # rep a32 movsb
        a.emit(0x66, 0x5A, 0x66, 0x59, 0x66, 0x5B, 0x66, 0x58)  # pop edx, ecx, ebx, eax
        a.emit(0x66, 0x5F, 0x66, 0x5E, 0x1F, 0x07)              # pop edi, esi, ds, es
        a.rel16(b"\xE9", "ctl_ok")
        a.label("ctl_up_fail")
        a.emit(0x66, 0x5A, 0x66, 0x59, 0x66, 0x5B, 0x66, 0x58)
        a.emit(0x66, 0x5F, 0x66, 0x5E, 0x1F, 0x07)
        a.rel16(b"\xE9", "ctl_fail")

        # DINE_ESC_SET_OVERLAY (0x504B):
        #   lpInData = { u32 src_off, u16 src_w, u16 src_h, u16 dst_x, u16 dst_y, u16 dst_w, u16 dst_h, u32 format }
        a.label("ctl_set_ov")
        a.emit(0x06, 0x1E, 0x56, 0x66, 0x50)  # push es, ds, si, eax
        a.emit(0x8E, 0x06); a.w(DG_MMIO_SEL)
        a.emit(0xC5, 0x76, 0x0A)          # lds si, [bp+10] (lpInData)
        a.emit(0x8C, 0xD8, 0x09, 0xF0)    # mov ax, ds; or ax, si
        a.rel8(0x74, "ctl_set_ov_fail")
        for src_off, dst_off in (
            (0, DINE_MMIO_OV_SRC_OFF),
            (4, DINE_MMIO_OV_SRC_WH),
            (8, DINE_MMIO_OV_DST_XY),
            (12, DINE_MMIO_OV_DST_WH),
            (16, DINE_MMIO_OV_FORMAT),
        ):
            if src_off == 0:
                a.emit(0x66, 0x8B, 0x04)
            else:
                a.emit(0x66, 0x8B, 0x44, src_off)
            a.emit(0x66, 0x26, 0xA3); a.w(dst_off)
        a.emit(0x66, 0x26, 0xC7, 0x06); a.w(DINE_MMIO_DOORBELL); a.d(DINE_OP_SET_OVERLAY)
        a.emit(0x66, 0x26, 0xA1); a.w(DINE_MMIO_STATUS)
        a.emit(0x66, 0x83, 0xF8, 0x01)    # STATUS_OK == 1
        a.emit(0x66, 0x58, 0x5E, 0x1F, 0x07)  # pop eax, si, ds, es (preserves ZF)
        a.rel8(0x74, "ctl_ok")
        a.rel8(0xEB, "ctl_fail")
        a.label("ctl_set_ov_fail")
        a.emit(0x66, 0x58, 0x5E, 0x1F, 0x07)
        a.rel8(0xEB, "ctl_fail")

        # DINE_ESC_CLEAR_OVERLAY (0x504C).
        a.label("ctl_clear_ov")
        a.emit(0x06, 0x66, 0x50)          # push es, eax
        a.emit(0x8E, 0x06); a.w(DG_MMIO_SEL)
        a.emit(0x66, 0x26, 0xC7, 0x06); a.w(DINE_MMIO_DOORBELL); a.d(DINE_OP_CLEAR_OVERLAY)
        a.emit(0x66, 0x58, 0x07)          # pop eax, es

        a.label("ctl_ok")
        a.emit(0xB8, 0x01, 0x00)          # return 1
        a.emit(0x1F, 0x5D)                # pop ds, bp
        a.emit(0xCA, 0x0E, 0x00)          # retf 14

        a.label("ctl_fail")
        a.emit(0x31, 0xC0)                # return 0
        a.emit(0x1F, 0x5D)                # pop ds, bp
        a.emit(0xCA, 0x0E, 0x00)          # retf 14

        a.label("ctl_chain")
        a.emit(0x1F, 0x5D)                # pop ds, bp
    a.jmp_far_ord(2, DIB_CONTROL)

    # 11) BitBlt (ordinal 1):
    #     --passthrough: pure JMP FAR DIBENG.1.
    #     default (accel): fast-path VRAM solid fills (BLACKNESS/WHITENESS) and
    #     VRAM-to-VRAM SRCCOPY via Dine ABI 1.3 MMIO with DIB_BeginAccess/DIB_EndAccess
    #     cursor exclusion, falling back to DIBENG.1 for everything else.
    exports[1] = a.tell()
    a.label("BitBlt")
    if accel:
        a.emit(0x1E)                      # push ds (save caller DS)
        a.load_dgroup_ds()
        a.emit(0x83, 0x3E); a.w(DG_ACCEL); a.emit(0x00)
        a.rel16(b"\x0F\x84", "blt_fb_ds")
        a.emit(0x83, 0x3E); a.w(DG_MMIO_SEL); a.emit(0x00)
        a.rel16(b"\x0F\x84", "blt_fb_ds")
        a.emit(0x55)                      # push bp
        a.emit(0x89, 0xE5)                # mov bp, sp
        a.emit(0x06, 0x56, 0x57, 0x66, 0x50, 0x66, 0x53, 0x51, 0x52)
        # Stack frame relative to BP (with saved caller DS at [bp+2], ret addr at [bp+4..7]):
        #   lpDestDev=[bp+36], DestxOrg=[bp+34], DestyOrg=[bp+32]
        #   lpSrcDev =[bp+28], SrcxOrg =[bp+26], SrcyOrg =[bp+24]
        #   xExt     =[bp+22], yExt    =[bp+20], Rop     =[bp+16] (dword)
        #   lpPBrush =[bp+12], lpDrawMode=[bp+8]
        a.emit(0xC4, 0x7E, 0x24)          # les di, [bp+36] (lpDestDev)
        a.emit(0x8C, 0xC0, 0x09, 0xF8)    # or es|di
        a.rel16(b"\x0F\x84", "blt_restore_fb")
        a.emit(0x26, 0x81, 0x3D, 0x50, 0x52)          # deType == 0x5250
        a.rel16(b"\x0F\x85", "blt_restore_fb")
        a.emit(0x26, 0xF7, 0x45, 0x1C); a.w(DE_VRAM)  # deFlags (+0x1C) & VRAM
        a.rel16(b"\x0F\x84", "blt_restore_fb")
        a.emit(0x26, 0xF7, 0x45, 0x1C); a.w(DE_BUSY)  # !(deFlags & BUSY)
        a.rel16(b"\x0F\x85", "blt_restore_fb")
        # Require non-negative DestxOrg/DestyOrg and positive xExt/yExt.
        a.emit(0x83, 0x7E, 0x22, 0x00); a.rel16(b"\x0F\x8C", "blt_restore_fb")  # DestxOrg >= 0
        a.emit(0x83, 0x7E, 0x20, 0x00); a.rel16(b"\x0F\x8C", "blt_restore_fb")  # DestyOrg >= 0
        a.emit(0x83, 0x7E, 0x16, 0x00); a.rel16(b"\x0F\x8E", "blt_restore_fb")  # xExt > 0
        a.emit(0x83, 0x7E, 0x14, 0x00); a.rel16(b"\x0F\x8E", "blt_restore_fb")  # yExt > 0

        # Check supported ROP before calling BeginAccess.
        a.emit(0x66, 0x8B, 0x46, 0x10)                # mov eax, [bp+16] (Rop)
        a.emit(0x66, 0x3D); a.d(0x00000042)           # BLACKNESS
        a.rel16(b"\x0F\x84", "blt_fill_ok")
        a.emit(0x66, 0x3D); a.d(0x00FF0062)           # WHITENESS
        a.rel16(b"\x0F\x84", "blt_fill_ok")
        a.emit(0x66, 0x3D); a.d(0x00CC0020)           # SRCCOPY
        a.rel16(b"\x0F\x84", "blt_check_src")
        a.rel16(b"\xE9", "blt_restore_fb")

        # Validate SRCCOPY source (using ES:DI so DS stays DGROUP!).
        a.label("blt_check_src")
        a.emit(0xC4, 0x7E, 0x1C)                      # les di, [bp+28] (lpSrcDev)
        a.emit(0x8C, 0xC0, 0x09, 0xF8)
        a.rel16(b"\x0F\x84", "blt_restore_fb")
        a.emit(0x26, 0x81, 0x3D, 0x50, 0x52)          # deType == 0x5250
        a.rel16(b"\x0F\x85", "blt_restore_fb")
        a.emit(0x26, 0xF7, 0x45, 0x1C); a.w(DE_VRAM)  # VRAM
        a.rel16(b"\x0F\x84", "blt_restore_fb")
        a.emit(0x26, 0xF7, 0x45, 0x1C); a.w(DE_BUSY)  # !BUSY
        a.rel16(b"\x0F\x85", "blt_restore_fb")
        a.emit(0x83, 0x7E, 0x1A, 0x00); a.rel16(b"\x0F\x8C", "blt_restore_fb")  # SrcxOrg >= 0
        a.emit(0x83, 0x7E, 0x18, 0x00); a.rel16(b"\x0F\x8C", "blt_restore_fb")  # SrcyOrg >= 0
        # Compute union rect (AX=left, BX=top, CX=right, DX=bottom) for cursor exclusion.
        a.emit(0x8B, 0x46, 0x22)                      # DestxOrg
        a.emit(0x8B, 0x56, 0x1A)                      # SrcxOrg
        a.emit(0x39, 0xD0); a.rel8(0x7E, "u_l"); a.emit(0x89, 0xD0)
        a.label("u_l")
        a.emit(0x8B, 0x5E, 0x20)                      # DestyOrg
        a.emit(0x8B, 0x4E, 0x18)                      # SrcyOrg
        a.emit(0x39, 0xCB); a.rel8(0x7E, "u_t"); a.emit(0x89, 0xCB)
        a.label("u_t")
        a.emit(0x8B, 0x4E, 0x22)                      # DestxOrg
        a.emit(0x8B, 0x56, 0x1A)                      # SrcxOrg
        a.emit(0x39, 0xD1); a.rel8(0x7D, "u_r"); a.emit(0x89, 0xD1)
        a.label("u_r")
        a.emit(0x03, 0x4E, 0x16)                      # += xExt
        a.emit(0x8B, 0x56, 0x20)                      # DestyOrg
        a.emit(0x8B, 0x76, 0x18)                      # SrcyOrg
        a.emit(0x39, 0xF2); a.rel8(0x7D, "u_b"); a.emit(0x89, 0xF2)
        a.label("u_b")
        a.emit(0x03, 0x56, 0x14)                      # += yExt
        a.rel8(0xEB, "blt_begin")

        a.label("blt_fill_ok")
        a.emit(0x8B, 0x46, 0x22)                      # left = DestxOrg
        a.emit(0x8B, 0x5E, 0x20)                      # top = DestyOrg
        a.emit(0x89, 0xC1); a.emit(0x03, 0x4E, 0x16)  # right = DestxOrg + xExt
        a.emit(0x89, 0xDA); a.emit(0x03, 0x56, 0x14)  # bottom = DestyOrg + yExt

        a.label("blt_begin")
        # DIB_BeginAccess(lpDestDev, left, top, right, bottom, FB_ACCESS_CURSOR)
        a.emit(0xFF, 0x76, 0x26)                      # lpDestDev.seg
        a.emit(0xFF, 0x76, 0x24)                      # lpDestDev.off
        a.emit(0x50, 0x53, 0x51, 0x52)                # left, top, right, bottom
        a.emit(0x6A, FB_ACCESS_CURSOR)                # FB_ACCESS_CURSOR (0x08)
        a.call_far_ord(2, DIB_BEGINACCESS)

        # Load ES = Dine MMIO selector (DS is still DGROUP).
        a.emit(0x8E, 0x06); a.w(DG_MMIO_SEL)
        # dst_xy = (DestyOrg << 16) | DestxOrg
        a.emit(0x66, 0x0F, 0xB7, 0x46, 0x22)
        a.emit(0x66, 0x0F, 0xB7, 0x5E, 0x20)
        a.emit(0x66, 0xC1, 0xE3, 0x10)
        a.emit(0x66, 0x09, 0xD8)
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_DST_XY)
        # wh = (yExt << 16) | xExt
        a.emit(0x66, 0x0F, 0xB7, 0x46, 0x16)
        a.emit(0x66, 0x0F, 0xB7, 0x5E, 0x14)
        a.emit(0x66, 0xC1, 0xE3, 0x10)
        a.emit(0x66, 0x09, 0xD8)
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_WH)
        # Dispatch ROP.
        a.emit(0x66, 0x8B, 0x46, 0x10)
        a.emit(0x66, 0x3D); a.d(0x00000042)
        a.rel8(0x74, "blt_black")
        a.emit(0x66, 0x3D); a.d(0x00FF0062)
        a.rel8(0x74, "blt_white")
        # SRCCOPY
        a.emit(0x66, 0x0F, 0xB7, 0x46, 0x1A)                # SrcxOrg
        a.emit(0x66, 0x0F, 0xB7, 0x5E, 0x18)                # SrcyOrg
        a.emit(0x66, 0xC1, 0xE3, 0x10)
        a.emit(0x66, 0x09, 0xD8)
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_SRC_XY)
        a.emit(0x66, 0xB8); a.d(DINE_OP_COPY_RECT)
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_DOORBELL)
        a.rel8(0xEB, "blt_status")

        a.label("blt_black")
        a.emit(0x66, 0x31, 0xC0)
        a.rel8(0xEB, "blt_submit_fill")
        a.label("blt_white")
        a.emit(0x66, 0xB8); a.d(0x00FFFFFF)
        a.emit(0x83, 0x3E); a.w(DG_BPP); a.emit(0x20)
        a.rel8(0x74, "blt_submit_fill")
        a.emit(0x66, 0xB8); a.d(0x0000FFFF)
        a.emit(0x83, 0x3E); a.w(DG_BPP); a.emit(0x10)
        a.rel8(0x74, "blt_submit_fill")
        a.emit(0x66, 0xB8); a.d(0x000000FF)
        a.label("blt_submit_fill")
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_COLOR)
        a.emit(0x66, 0xB8); a.d(DINE_OP_FILL_RECT)
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_DOORBELL)

        a.label("blt_status")
        a.emit(0x66, 0x26, 0xA1); a.w(DINE_MMIO_STATUS)
        a.emit(0x66, 0x50)                            # save status EAX
        # DIB_EndAccess(lpDestDev, FB_ACCESS_CURSOR)
        a.emit(0xFF, 0x76, 0x26)
        a.emit(0xFF, 0x76, 0x24)
        a.emit(0x6A, FB_ACCESS_CURSOR)                # FB_ACCESS_CURSOR (0x08)
        a.call_far_ord(2, DIB_ENDACCESS)
        a.emit(0x66, 0x58)                            # restore status EAX
        a.emit(0x66, 0x83, 0xF8, 0x01)                # STATUS_OK == 1
        a.rel8(0x75, "blt_restore_fb")
        a.emit(0x5A, 0x59, 0x66, 0x5B, 0x66, 0x58, 0x5F, 0x5E, 0x07, 0x5D, 0x1F)
        a.emit(0xB8, 0x01, 0x00)                      # return 1
        a.emit(0xCA, 0x20, 0x00)                      # retf 32

        a.label("blt_restore_fb")
        a.emit(0x5A, 0x59, 0x66, 0x5B, 0x66, 0x58, 0x5F, 0x5E, 0x07, 0x5D)
        a.label("blt_fb_ds")
        a.emit(0x1F)                                  # pop caller DS
    a.jmp_far_ord(2, DIB_BITBLT)

    # 12) Palette and cursor wrappers appending lpDriverPDevice from DGROUP.
    def emit_ext_wrapper(export_ord: int, name: str, dib_ord: int, arg_bytes: int, prog_dac: bool = False) -> None:
        exports[export_ord] = a.tell()
        a.label(name)
        a.emit(0x55)                          # push bp
        a.emit(0x89, 0xE5)                    # mov bp, sp
        a.emit(0x1E)                          # push ds
        a.load_dgroup_ds()
        a.emit(0x83, 0x3E); a.w(DG_PDEV_SEG); a.emit(0x00)
        a.rel16(b"\x0F\x84", f"{name}_null")
        for off in range(6 + arg_bytes - 2, 4, -2):
            a.emit(0xFF, 0x76, off)
        a.emit(0xFF, 0x36); a.w(DG_PDEV_SEG)  # push lpDriverPDevice.seg
        a.emit(0xFF, 0x36); a.w(DG_PDEV_OFF)  # push lpDriverPDevice.off
        a.call_far_ord(2, dib_ord)
        if prog_dac:
            # SetPalette(wStart=[bp+12], wCount=[bp+10], lpPalette=[bp+6])
            a.emit(0x83, 0x3E); a.w(DG_BPP); a.emit(0x08)
            a.rel8(0x75, "sp_done")
            a.emit(0x50, 0x51, 0x52, 0x56, 0x06)  # push ax,cx,dx,si,es
            a.emit(0x8B, 0x4E, 0x0A)              # mov cx, [bp+10] (wCount)
            a.rel8(0xE3, "sp_pop")                # jcxz sp_pop
            a.emit(0xC4, 0x76, 0x06)              # les si, [bp+6] (lpPalette)
            a.emit(0x8C, 0xC2, 0x09, 0xF2)        # mov dx, es; or dx, si
            a.rel8(0x74, "sp_pop")
            a.emit(0x9C, 0xFA)                    # pushf; cli
            a.emit(0xBA, 0xC8, 0x03)              # mov dx, 0x3C8 (DAC write index)
            a.emit(0x8A, 0x46, 0x0C)              # mov al, [bp+12] (wStart)
            a.emit(0xEE)                          # out dx, al
            a.emit(0x42)                          # mov dx, 0x3C9 (DAC data)
            a.label("sp_loop")
            a.emit(0x26, 0x8A, 0x04, 0xC0, 0xE8, 0x02, 0xEE)      # R >> 2
            a.emit(0x26, 0x8A, 0x44, 0x01, 0xC0, 0xE8, 0x02, 0xEE)  # G >> 2
            a.emit(0x26, 0x8A, 0x44, 0x02, 0xC0, 0xE8, 0x02, 0xEE)  # B >> 2
            a.emit(0x83, 0xC6, 0x04)              # add si, 4 (next COLORREF)
            a.rel8(0xE2, "sp_loop")               # loop sp_loop
            a.emit(0x9D)                          # popf
            a.label("sp_pop")
            a.emit(0x07, 0x5E, 0x5A, 0x59, 0x58)  # pop es,si,dx,cx,ax
            a.label("sp_done")
        a.rel8(0xEB, f"{name}_exit")
        a.label(f"{name}_null")
        a.emit(0x31, 0xC0)                    # xor ax, ax
        a.label(f"{name}_exit")
        a.emit(0x1F, 0x5D)                    # pop ds, bp
        if arg_bytes == 0:
            a.emit(0xCB)                      # retf
        else:
            a.emit(0xCA); a.w(arg_bytes)      # retf arg_bytes

    emit_ext_wrapper(22, "SETPALETTE", DIB_SETPALETTEEXT, 8, prog_dac=True)
    emit_ext_wrapper(23, "GETPALETTE", DIB_GETPALETTEEXT, 8)
    emit_ext_wrapper(24, "SETPALETTETRANSLATE", DIB_SETPALETTETRANSLATEEXT, 4)
    emit_ext_wrapper(25, "GETPALETTETRANSLATE", DIB_GETPALETTETRANSLATEEXT, 4)
    emit_ext_wrapper(26, "UPDATECOLORS", DIB_UPDATECOLORSEXT, 12)
    emit_ext_wrapper(102, "SETCURSOR", DIB_SETCURSOREXT, 4)
    emit_ext_wrapper(103, "MOVECURSOR", DIB_MOVECURSOREXT, 4)
    emit_ext_wrapper(104, "CHECKCURSOR", DIB_CHECKCURSOREXT, 0)

    # 13) GetDriverResourceID (ordinal 450, Pascal 6-byte args -> retf 6):
    #     GetDriverResourceID(wResId, lpResType) -> returns MAKEINTRESOURCE(wResId) in DX:AX.
    exports[450] = a.tell()
    a.label("GetDriverResourceID")
    a.emit(0x55)                          # push bp
    a.emit(0x89, 0xE5)                    # mov bp, sp
    a.emit(0x8B, 0x46, 0x0A)              # mov ax, [bp+10] (wResId)
    a.emit(0x31, 0xD2)                    # xor dx, dx (high word 0 -> MAKEINTRESOURCE)
    a.emit(0x5D)                          # pop bp
    a.emit(0xCA, 0x06, 0x00)              # retf 6

    # 14) UserRepaintDisable (ordinal 500, Pascal 2-byte arg -> retf 2):
    exports[500] = a.tell()
    a.label("UserRepaintDisable")
    a.emit(0x31, 0xC0)                    # xor ax, ax
    a.emit(0xCA, 0x02, 0x00)              # retf 2

    # 15) ValidateMode (ordinal 700): scans DGROUP mode table for (width, height, bpp).
    exports[700] = a.tell()
    a.label("ValidateMode")
    a.emit(0x55)                          # push bp
    a.emit(0x89, 0xE5)                    # mov bp, sp
    a.emit(0x1E, 0x06, 0x56, 0x57, 0x51, 0x52)
    a.load_dgroup_ds()
    a.emit(0xC4, 0x7E, 0x06)              # les di, [bp+6] (lpValMode)
    a.emit(0x26, 0x8B, 0x4D, 0x02)        # cx = bpp
    a.emit(0x26, 0x8B, 0x55, 0x04)        # dx = xres
    a.emit(0x26, 0x8B, 0x45, 0x06)        # ax = yres
    a.emit(0xBE); a.w(DG_MODE_TABLE)
    a.label("vm_loop")
    a.emit(0x83, 0x3C, 0x00); a.rel8(0x74, "vm_no")
    a.emit(0x39, 0x14); a.rel8(0x75, "vm_next")
    a.emit(0x39, 0x44, 0x02); a.rel8(0x75, "vm_next")
    a.emit(0x39, 0x4C, 0x04); a.rel8(0x74, "vm_yes")
    a.label("vm_next")
    a.emit(0x83, 0xC6, 0x08); a.rel8(0xEB, "vm_loop")
    a.label("vm_yes")
    a.emit(0x31, 0xC0); a.rel8(0xEB, "vm_done")
    a.label("vm_no")
    a.emit(0xB8, 0x02, 0x00)
    a.label("vm_done")
    a.emit(0x5A, 0x59, 0x5F, 0x5E, 0x07, 0x1F, 0x5D)
    a.emit(0xCA, 0x04, 0x00)              # retf 4

    # 14) Pass-through DIBENG ordinal jump thunks for all remaining exports.
    for export_ord, export_name, dib_ord in DIBENG_THUNKS:
        exports[export_ord] = a.tell()
        a.label(export_name)
        a.jmp_far_ord(2, dib_ord)

    return a.finalize(), exports, a.relocs


def _build_entry_table(exports: dict[int, int]) -> bytes:
    """Encode fixed-segment (seg 1) NE entry table covering sparse ordinals cleanly."""
    out = bytearray()
    ordered = sorted(exports.items())
    cur = 1
    idx = 0
    while idx < len(ordered):
        ordinal = ordered[idx][0]
        if ordinal > cur:
            gap = ordinal - cur
            while gap > 0:
                chunk = min(gap, 255)
                out.extend((chunk, 0x00))
                gap -= chunk
            cur = ordinal
        bundle: list[int] = []
        while idx < len(ordered) and ordered[idx][0] == cur and len(bundle) < 255:
            bundle.append(ordered[idx][1])
            idx += 1
            cur += 1
        out.extend((len(bundle), 0x01))
        for offset in bundle:
            out.append(0x03)  # exported + shared data
            out.extend(struct.pack("<H", offset))
    out.append(0x00)
    return bytes(out)


def _build_name_table_with_ordinals(module_name: str, exports: dict[int, int]) -> bytes:
    out = bytearray()
    mod = module_name.encode("ascii")
    out.append(len(mod))
    out.extend(mod)
    out.extend(struct.pack("<H", 0))
    for ordinal in sorted(exports):
        sym = EXPORT_NAMES[ordinal].encode("ascii")
        out.append(len(sym))
        out.extend(sym)
        out.extend(struct.pack("<H", ordinal))
    out.append(0)
    return bytes(out)


def _pad_align(data: bytes, align: int = 16) -> bytes:
    rem = len(data) % align
    return data if rem == 0 else data + bytes(align - rem)


def _build_oembin_resources() -> list[tuple[int | str, int, bytes]]:
    """Build standard Win95 DISPLAY.DRV OEMBIN resources (#1, #2, FONTS)."""
    # OEMBIN #1 (CONFIG): 9 display metric words + 20 default Win95 system COLORREFs.
    metrics = (14, 18, 2, 2, 1, 1, 0, 1, 1)
    sys_colors = (
        0x00C0C0C0, 0x00808000, 0x00800000, 0x00808080, 0x00C0C0C0,
        0x00FFFFFF, 0x00000000, 0x00000000, 0x00000000, 0x00FFFFFF,
        0x00C0C0C0, 0x00C0C0C0, 0x00808080, 0x00800000, 0x00FFFFFF,
        0x00C0C0C0, 0x00808080, 0x00808080, 0x00000000, 0x00C0C0C0,
    )
    res_config = _pad_align(struct.pack("<9H20I", *metrics, *sys_colors), 16)

    # OEMBIN #2 (COLORTAB): count (48) + 48 standard RGB COLORREF entries.
    palette_48 = (
        0x008080FF, 0x00E8FFFF, 0x0080FF80, 0x0080FF00, 0x00FFFF80, 0x00FF8000, 0x00C080FF, 0x00FF80FF,
        0x000000FF, 0x0080FFFF, 0x0000FF80, 0x0040FF00, 0x00FFFF00, 0x00C08000, 0x00C08080, 0x00FF00FF,
        0x00404080, 0x0000FFFF, 0x0000FF00, 0x00808000, 0x00804000, 0x00FF8080, 0x00400080, 0x008000FF,
        0x00000080, 0x000080FF, 0x00008000, 0x00408000, 0x00FF0000, 0x00A00000, 0x00800080, 0x00FF0080,
        0x00000040, 0x00004080, 0x00004000, 0x00404000, 0x00800000, 0x00400000, 0x00400040, 0x00800040,
        0x00000000, 0x00008080, 0x00408080, 0x00808080, 0x00808040, 0x00C0C0C0, 0x00400040, 0x00FFFFFF,
    )
    res_colortab = _pad_align(struct.pack("<H48I", len(palette_48), *palette_48), 16)

    # OEMBIN FONTS: 3 packed Win16 LOGFONT entries (OEM fixed, ANSI fixed, ANSI variable).
    def logfont(height: int, width: int, charset: int, pitch_family: int, face: bytes) -> bytes:
        return struct.pack("<HHHHHBBBBBBBB", height, width, 0, 0, 0, 0, 0, 0, charset, 0, 2, 2, pitch_family) + face + b"\x00"

    res_fonts = _pad_align(
        logfont(12, 8, 0xFF, 0x01, b"Terminal")
        + logfont(12, 9, 0x00, 0x01, b"Courier")
        + logfont(12, 9, 0x00, 0x02, b"MS Sans Serif"),
        16,
    )
    return [
        (1, 0x1070, res_config),
        (2, 0x1030, res_colortab),
        ("FONTS", 0x1030, res_fonts),
    ]


def _build_resource_table(
    specs: list[tuple[int | str, int, bytes]],
    res_data_file_off: int,
    align_shift: int = 4,
) -> tuple[bytes, bytes]:
    """Build NE resource table and aligned payload bytes for OEMBIN specs."""
    align = 1 << align_shift
    assert res_data_file_off % align == 0
    names_off = 2 + 8 + len(specs) * 12 + 2
    type_name_off = names_off
    names = bytearray(b"\x06OEMBIN")
    id_offsets: dict[str, int] = {}
    for res_id, _, _ in specs:
        if isinstance(res_id, str) and res_id not in id_offsets:
            id_offsets[res_id] = names_off + len(names)
            raw = res_id.encode("ascii")
            names.append(len(raw))
            names.extend(raw)
    names.append(0)

    table = bytearray()
    table.extend(struct.pack("<H", align_shift))
    table.extend(struct.pack("<HHI", type_name_off, len(specs), 0))
    payload = bytearray()
    cur_off = res_data_file_off
    for res_id, flags, blob in specs:
        assert len(blob) % align == 0
        rn_id = (0x8000 | res_id) if isinstance(res_id, int) else id_offsets[res_id]
        table.extend(struct.pack("<HHHHHH", cur_off >> align_shift, len(blob) >> align_shift, flags, rn_id, 0, 0))
        payload.extend(blob)
        cur_off += len(blob)
    table.extend(b"\x00\x00")
    table.extend(names)
    return bytes(table), bytes(payload)


def build_ne_driver(width: int, height: int, bpp: int, accel: bool) -> bytes:
    """Assemble a deterministic, spec-compliant 16-bit Windows NE DINE.DRV."""
    code, exports, relocs = emit_code(accel)
    dgroup = build_dgroup(width, height, bpp, accel)
    res_specs = _build_oembin_resources()
    dummy_res_table, _ = _build_resource_table(res_specs, 0, 4)

    modules = ["KERNEL", "DIBENG"]
    imported_names = bytearray(b"\x00")
    module_name_offsets: list[int] = []
    for mod in modules:
        module_name_offsets.append(len(imported_names))
        raw = mod.encode("ascii")
        imported_names.append(len(raw))
        imported_names.extend(raw)

    import_func_offsets: dict[str, int] = {}
    for _, rtype, _, _, param2 in relocs:
        if rtype == NE_RELOC_IMPORTNAME:
            assert isinstance(param2, str)
            if param2 not in import_func_offsets:
                import_func_offsets[param2] = len(imported_names)
                raw = param2.encode("ascii")
                imported_names.append(len(raw))
                imported_names.extend(raw)

    reloc_bytes = bytearray()
    reloc_bytes.extend(struct.pack("<H", len(relocs)))
    for atype, rtype, seg_off, p1, p2 in relocs:
        val2 = import_func_offsets[p2] if rtype == NE_RELOC_IMPORTNAME else int(p2)
        reloc_bytes.extend(struct.pack("<BBHHH", atype, rtype, seg_off, p1, val2))

    seg_table_off = 0x40
    seg_table_len = 2 * 8
    res_table_off = seg_table_off + seg_table_len
    resident_names_off = res_table_off + len(dummy_res_table)
    resident_names = _build_name_table_with_ordinals("DISPLAY", exports)
    mod_ref_off = resident_names_off + len(resident_names)
    mod_ref = b"".join(struct.pack("<H", off) for off in module_name_offsets)
    imp_names_off = mod_ref_off + len(mod_ref)
    entry_table_off = imp_names_off + len(imported_names)
    entry_table = _build_entry_table(exports)
    desc = b"PIL Dine Display Driver"
    nonres_names = bytes([len(desc)]) + desc + struct.pack("<H", 0) + b"\x00"

    mz = bytearray(64)
    mz[0:2] = b"MZ"
    struct.pack_into("<H", mz, 0x02, 64)
    struct.pack_into("<H", mz, 0x04, 1)
    struct.pack_into("<H", mz, 0x08, 4)
    struct.pack_into("<H", mz, 0x18, 0x40)
    struct.pack_into("<I", mz, 0x3C, 0x40)
    ne_off = 0x40

    ne_header_end = ne_off + entry_table_off + len(entry_table)
    nonres_file_off = ne_header_end
    align_shift = 4
    align = 1 << align_shift

    def align_up(n: int) -> int:
        return (n + align - 1) & ~(align - 1)

    seg1_file_off = align_up(nonres_file_off + len(nonres_names))
    seg1_total = len(code) + len(reloc_bytes)
    seg2_file_off = align_up(seg1_file_off + seg1_total)
    res_data_file_off = align_up(seg2_file_off + len(dgroup))
    res_table, res_payload = _build_resource_table(res_specs, res_data_file_off, align_shift)
    assert len(res_table) == len(dummy_res_table)

    seg1_flags = NE_SEG_PRELOAD | 0x0020 | NE_SEG_RELOCINFO | NE_SEG_IOPL3  # PURE | PRELOAD | RELOCINFO | IOPL3
    seg2_flags = NE_SEG_DATA | 0x0020 | NE_SEG_PRELOAD | NE_SEG_IOPL3

    seg_table = struct.pack(
        "<HHHH", seg1_file_off >> align_shift, len(code), seg1_flags, len(code)
    ) + struct.pack(
        "<HHHH", seg2_file_off >> align_shift, len(dgroup), seg2_flags, len(dgroup)
    )

    ne = bytearray(64)
    ne[0:2] = b"NE"
    ne[2] = 5
    ne[3] = 10
    struct.pack_into("<H", ne, 0x04, entry_table_off)
    struct.pack_into("<H", ne, 0x06, len(entry_table))
    struct.pack_into("<I", ne, 0x08, 0)
    struct.pack_into("<H", ne, 0x0C, 0x8201)  # DLL | WinAPI | SINGLEDATA (matches DISPLAY.DRV)
    struct.pack_into("<H", ne, 0x0E, 2)       # auto data segment = seg 2
    struct.pack_into("<H", ne, 0x10, 0)       # no local heap (matches VBEMP.DRV)
    struct.pack_into("<HH", ne, 0x14, 0, 1)   # CS:IP = 1:0x0000 (LibMain)
    struct.pack_into("<H", ne, 0x1C, 2)       # 2 segments
    struct.pack_into("<H", ne, 0x1E, len(modules))
    struct.pack_into("<H", ne, 0x20, len(nonres_names))
    struct.pack_into("<H", ne, 0x22, seg_table_off)
    struct.pack_into("<H", ne, 0x24, res_table_off)
    struct.pack_into("<H", ne, 0x26, resident_names_off)
    struct.pack_into("<H", ne, 0x28, mod_ref_off)
    struct.pack_into("<H", ne, 0x2A, imp_names_off)
    struct.pack_into("<I", ne, 0x2C, nonres_file_off)
    struct.pack_into("<H", ne, 0x32, align_shift)
    ne[0x36] = 0x02  # target OS: Windows
    ne[0x37] = 0x00  # no gangload/fastload area
    struct.pack_into("<H", ne, 0x3E, 0x0400)

    out = bytearray(mz)
    out.extend(ne)
    out.extend(seg_table)
    out.extend(res_table)
    out.extend(resident_names)
    out.extend(mod_ref)
    out.extend(imported_names)
    out.extend(entry_table)
    assert len(out) == nonres_file_off
    out.extend(nonres_names)
    out.extend(bytes(seg1_file_off - len(out)))
    out.extend(code)
    out.extend(reloc_bytes)
    out.extend(bytes(seg2_file_off - len(out)))
    out.extend(dgroup)
    out.extend(bytes(res_data_file_off - len(out)))
    out.extend(res_payload)
    return bytes(out)


def render_inf(width: int, height: int, bpp: int, accel: bool) -> bytes:
    flavor = "Dine 1.3 MMIO" if accel else "Pass-through Baseline"
    lines = [
        f"; INF for PIL original Windows 95/98 display driver ({flavor})",
        "[version]",
        'signature="$CHICAGO$"',
        "Class=DISPLAY",
        "Provider=%Mfg%",
        "DriverVer=12/29/2026,1.3.0.0",
        "",
        "[DestinationDirs]",
        "DefaultDestDir = 11",
        "Driver.Copy = 11",
        "",
        "[SourceDisksNames]",
        '1="PIL Dine Display Driver Disk",,0',
        "",
        "[SourceDisksFiles]",
        "dine.drv=1",
        "",
        "[Manufacturer]",
        "%Mfg%=Mfg",
        "",
        "[Mfg]",
        "%DeviceDesc% = VGA, *PNP0900",
        "%DeviceDesc% = VGA, *PNP0917",
        "%DeviceDescPCI% = PCIVID, PCI\\VEN_FFFE&DEV_5049",
        "%DeviceDescPCI% = PCIVID, PCI\\CC_0300",
        "",
        "[PCIVID]",
        "CopyFiles=Driver.Copy",
        "DelReg=Prev.DelReg",
        "AddReg=Driver.AddReg",
        "",
        "[VGA]",
        "CopyFiles=Driver.Copy",
        "DelReg=Prev.DelReg",
        "AddReg=Driver.AddReg",
        "LogConfig=VGA.LogConfig",
        "",
        "[VGA.LogConfig]",
        "ConfigPriority=HARDWIRED",
        "IOConfig=3B0-3BB",
        "IOConfig=3C0-3DF",
        "MemConfig=A0000-AFFFF",
        "MemConfig=B8000-BFFFF",
        "MemConfig=C0000-C7FFF",
        "",
        "[Driver.Copy]",
        "dine.drv",
        "",
        "[Prev.DelReg]",
        "HKR,,Ver",
        "HKR,,DevLoader",
        "HKR,DEFAULT",
        "HKR,MODES",
        "HKR,CURRENT",
        "",
        "[Driver.AddReg]",
        "HKR,,Ver,,4.0",
        "HKR,,DevLoader,,*vdd",
        f'HKR,DEFAULT,Mode,,"{bpp},{width},{height}"',
        "HKR,DEFAULT,drv,,dine.drv",
        'HKR,DEFAULT,vdd,,"*vdd,*vflatd"',
        "HKR,DEFAULT,RefreshRate,,-1",
        "HKR,DEFAULT,DDC,,0",
        'HKR,"MODES\\4\\640,480",drv,,vga.drv',
        'HKR,"MODES\\4\\640,480",vdd,,*vdd',
        'HKR,"MODES\\8\\640,480"',
        'HKR,"MODES\\8\\800,600"',
        'HKR,"MODES\\8\\1024,768"',
        'HKR,"MODES\\16\\640,480"',
        'HKR,"MODES\\16\\800,600"',
        'HKR,"MODES\\16\\1024,768"',
        'HKR,"MODES\\32\\640,480"',
        'HKR,"MODES\\32\\800,600"',
        'HKR,"MODES\\32\\1024,768"',
        "",
        "[Strings]",
        'Mfg="PIL Dine"',
        f'DeviceDesc="PIL Dine VESA/VBE Display Driver ({flavor})"',
        f'DeviceDescPCI="PIL Dine PCI VESA/VBE Display Driver ({flavor})"',
        "",
    ]
    return "\r\n".join(lines).encode("ascii")


def check_ne(data: bytes) -> dict[str, object]:
    """Parse and validate an NE display driver binary. Raises ValueError on any error."""
    if len(data) < 0x80 or data[:2] != b"MZ":
        raise ValueError("missing MZ header")
    (ne_off,) = struct.unpack_from("<I", data, 0x3C)
    if ne_off + 0x40 > len(data) or data[ne_off:ne_off + 2] != b"NE":
        raise ValueError("missing NE header")
    (
        entry_off, entry_len, _, flags, auto_data, _, _, ip, cs, _, _,
        seg_count, mod_count, nonres_len, seg_table_off, _, res_names_off,
        mod_ref_off, imp_names_off, nonres_off, _, align_shift, _,
    ) = struct.unpack_from("<HHIHHHHHHHH HHHHHHHH IHHH", data, ne_off + 0x04)
    exe_type = data[ne_off + 0x36]
    if exe_type != 0x02:
        raise ValueError(f"unexpected NE exe_type: {exe_type:#x}")
    if not (flags & 0x8000):
        raise ValueError("NE DLL flag (0x8000) not set")
    if seg_count != 2 or auto_data != 2:
        raise ValueError(f"unexpected segment layout: count={seg_count} auto={auto_data}")
    if cs != 1 or ip != 0:
        raise ValueError(f"unexpected entry CS:IP {cs}:{ip:#x}")

    align = 1 << align_shift
    segments = []
    for i in range(seg_count):
        sector, length, seg_flags, min_alloc = struct.unpack_from(
            "<HHHH", data, ne_off + seg_table_off + i * 8
        )
        start = sector * align
        if start + length > len(data):
            raise ValueError(f"segment {i + 1} extends past EOF")
        segments.append((start, length, seg_flags, min_alloc))

    def read_imp_name(offset: int) -> str:
        base = ne_off + imp_names_off + offset
        n = data[base]
        return data[base + 1:base + 1 + n].decode("ascii")

    modules = []
    for i in range(mod_count):
        (moff,) = struct.unpack_from("<H", data, ne_off + mod_ref_off + i * 2)
        modules.append(read_imp_name(moff))

    ep = ne_off + entry_off
    ep_end = ep + entry_len
    ordinal = 1
    entries: dict[int, tuple[int, int]] = {}
    while ep < ep_end:
        count = data[ep]
        ep += 1
        if count == 0:
            break
        kind = data[ep]
        ep += 1
        if kind == 0x00:
            ordinal += count
            continue
        if kind == 0xFF:
            for _ in range(count):
                seg = data[ep + 3]
                (off,) = struct.unpack_from("<H", data, ep + 4)
                entries[ordinal] = (seg, off)
                ordinal += 1
                ep += 6
        else:
            for _ in range(count):
                (off,) = struct.unpack_from("<H", data, ep + 1)
                entries[ordinal] = (kind, off)
                ordinal += 1
                ep += 3

    required = set(range(1, 32)) | {101, 102, 103, 104, 105, 450, 500, 700}
    missing = sorted(required - set(entries))
    if missing:
        raise ValueError(f"missing required export ordinals: {missing}")

    s1_start, s1_len, s1_flags, _ = segments[0]
    relocs = []
    if s1_flags & NE_SEG_RELOCINFO:
        rp = s1_start + s1_len
        (rcount,) = struct.unpack_from("<H", data, rp)
        rp += 2
        for _ in range(rcount):
            atype, rtype, soff, p1, p2 = struct.unpack_from("<BBHHH", data, rp)
            rp += 8
            width_needed = 4 if atype == NE_RELOC_PTR else 2
            if soff + width_needed > s1_len:
                raise ValueError(f"relocation offset {soff:#x} outside segment 1")
            if (rtype & 0x04) == 0:
                (chain_next,) = struct.unpack_from("<H", data, s1_start + soff)
                if chain_next != 0xFFFF:
                    raise ValueError(f"non-additive relocation at {soff:#x} must terminate with 0xFFFF (got {chain_next:#06x})")
            if rtype == NE_RELOC_INTERNALREF:
                if not 1 <= p1 <= seg_count:
                    raise ValueError(f"internal ref segment out of range: {p1}")
                relocs.append((atype, rtype, p1, p2, soff))
            elif rtype == NE_RELOC_IMPORTORD:
                if not 1 <= p1 <= len(modules):
                    raise ValueError(f"relocation module index out of range: {p1}")
                relocs.append((atype, rtype, modules[p1 - 1], p2, soff))
            elif rtype == NE_RELOC_IMPORTNAME:
                if not 1 <= p1 <= len(modules):
                    raise ValueError(f"relocation module index out of range: {p1}")
                relocs.append((atype, rtype, modules[p1 - 1], read_imp_name(p2), soff))
            else:
                raise ValueError(f"unexpected relocation type: {rtype}")

    rp = ne_off + res_names_off
    resident_names = {}
    while data[rp] != 0:
        n = data[rp]
        name = data[rp + 1:rp + 1 + n].decode("ascii")
        (ord_num,) = struct.unpack_from("<H", data, rp + 1 + n)
        resident_names[ord_num] = name
        rp += 3 + n

    if nonres_off + nonres_len > len(data):
        raise ValueError("non-resident name table truncated")

    # Parse and validate NE resource table.
    res_table_off = struct.unpack_from("<H", data, ne_off + 0x24)[0]
    rt_base = ne_off + res_table_off
    (r_shift,) = struct.unpack_from("<H", data, rt_base)
    r_align = 1 << r_shift
    rp = rt_base + 2
    resources: dict[str, dict[int | str, tuple[int, int, int]]] = {}
    while True:
        (tid,) = struct.unpack_from("<H", data, rp)
        if tid == 0:
            break
        cnt = struct.unpack_from("<H", data, rp + 2)[0]
        if tid & 0x8000:
            tname = f"#{tid & 0x7FFF}"
        else:
            tn_pos = rt_base + tid
            tname = data[tn_pos + 1:tn_pos + 1 + data[tn_pos]].decode("ascii")
        rp += 8
        bucket = resources.setdefault(tname, {})
        for _ in range(cnt):
            roff, rlen, rfl, rid = struct.unpack_from("<HHHH", data, rp)
            rp += 12
            start, length = roff * r_align, rlen * r_align
            if start + length > len(data):
                raise ValueError(f"resource {tname}:{rid:#x} extends past EOF")
            if rid & 0x8000:
                key: int | str = rid & 0x7FFF
            else:
                rn_pos = rt_base + rid
                key = data[rn_pos + 1:rn_pos + 1 + data[rn_pos]].decode("ascii")
            bucket[key] = (start, length, rfl)

    oembin = resources.get("OEMBIN", {})
    for req_key in (1, 2, "FONTS"):
        if req_key not in oembin:
            raise ValueError(f"missing required OEMBIN resource: {req_key}")

    return {
        "modules": modules,
        "entries": entries,
        "relocs": relocs,
        "resident_names": resident_names,
        "segments": segments,
        "resources": resources,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, help="directory to write DINE.DRV and DINE.INF")
    parser.add_argument("--size", choices=SIZES, default="1024x768")
    parser.add_argument("--bpp", type=int, choices=BPPS, default=8)
    parser.add_argument("--passthrough", action="store_true",
                        help="Stage 2a baseline without Dine 1.3 MMIO BitBlt hooks")
    parser.add_argument("--check-ne", type=Path, help="validate an existing NE driver file")
    args = parser.parse_args(argv)

    if args.check_ne is not None:
        info = check_ne(args.check_ne.read_bytes())
        print(f"OK: {len(info['entries'])} exports, {len(info['relocs'])} relocs, modules={info['modules']}")
        return 0

    if args.output_dir is None:
        parser.error("--output-dir is required unless --check-ne is given")

    width, height = (int(part) for part in args.size.split("x"))
    accel = not args.passthrough
    drv_bytes = build_ne_driver(width, height, args.bpp, accel)
    check_ne(drv_bytes)
    inf_bytes = render_inf(width, height, args.bpp, accel)

    args.output_dir.mkdir(parents=True, exist_ok=True)
    (args.output_dir / "dine.drv").write_bytes(drv_bytes)
    (args.output_dir / "dine.inf").write_bytes(inf_bytes)
    mode = "accelerated (Dine 1.3 MMIO)" if accel else "pass-through baseline (Stage 2a)"
    print(f"Wrote dine.drv ({len(drv_bytes)} bytes) and dine.inf [{args.size}x{args.bpp}, {mode}] to {args.output_dir}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
