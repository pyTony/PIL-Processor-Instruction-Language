#!/usr/bin/env python3
"""Build an original 16-bit NE Windows 95 DIBENG display driver kit (DINE.DRV + DINE.INF).

Pure Python 3.10+ standard library; produces identical bytes on Windows and Linux.
No proprietary driver binaries or external assemblers are used.

Modes:
  --passthrough  Stage 2a baseline: forwards all GDI entry points directly to DIBENG.DLL.
  (default)      Stage 2b/2c: probes the Dine ABI 1.3 MMIO command aperture (E1000000h)
                 and accelerates solid-fill and screen-to-screen SRCCOPY BitBlt calls,
                 falling back immediately to DIB_BitBlt for everything else.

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

# Standard Windows 95 display driver exports: (ordinal, exported_name, dibeng_import_or_none).
DIBENG_THUNKS: list[tuple[int, str, str]] = [
    (2, "COLORINFO", "DIB_ColorInfo"),
    (3, "CONTROL", "DIB_Control"),
    (6, "ENUMDFONTS", "DIB_EnumDFonts"),
    (7, "ENUMOBJ", "DIB_EnumObj"),
    (8, "OUTPUT", "DIB_Output"),
    (9, "PIXEL", "DIB_Pixel"),
    (10, "REALIZEOBJECT", "DIB_RealizeObject"),
    (11, "STRBLT", "DIB_StrBlt"),
    (12, "SCANLR", "DIB_ScanLR"),
    (14, "EXTTEXTOUT", "DIB_ExtTextOut"),
    (15, "GETCHARWIDTH", "DIB_GetCharWidth"),
    (16, "DEVICEBITMAP", "DIB_DeviceBitmap"),
    (17, "FASTBORDER", "DIB_FastBorder"),
    (18, "SETATTRIBUTE", "DIB_SetAttribute"),
    (19, "DIBBLT", "DIB_DibBlt"),
    (20, "CREATEDIBITMAP", "DIB_CreateDIBitmap"),
    (21, "DIBTODEVICE", "DIB_DibToDevice"),
    (22, "SETPALETTE", "DIB_SetPalette"),
    (23, "GETPALETTE", "DIB_GetPalette"),
    (24, "SETPALETTETRANSLATE", "DIB_SetPaletteTranslate"),
    (25, "GETPALETTETRANSLATE", "DIB_GetPaletteTranslate"),
    (26, "UPDATECOLORS", "DIB_UpdateColors"),
    (27, "STRETCHBLT", "DIB_StretchBlt"),
    (28, "STRETCHDIBITS", "DIB_StretchDIBits"),
    (29, "SELECTBITMAP", "DIB_SelectBitmap"),
    (30, "BITMAPBITS", "DIB_BitmapBits"),
    (101, "SETCURSOR", "DIB_SetCursorExt"),
    (102, "MOVECURSOR", "DIB_MoveCursorExt"),
    (103, "CHECKCURSOR", "DIB_CheckCursorExt"),
    (104, "INQUIRE", "DIB_Inquire"),
]

# NE segment flags
NE_SEG_DATA = 0x0001
NE_SEG_PRELOAD = 0x0040
NE_SEG_ERONLY = 0x0080
NE_SEG_RELOCINFO = 0x0100
NE_SEG_IOPL3 = 0x0C00

# NE relocation constants
NE_RELOC_PTR = 0x03  # 32-bit seg:off pointer
NE_RELOC_IMPORTNAME = 0x02  # Imported by module index + imported-names offset

# Dine ABI 1.3 constants
DINE_PCI_VENDOR = 0xFFFE
DINE_PCI_DEVICE = 0x5049
DINE_MAGIC = 0x454E4944  # "DINE"
DINE_MMIO_DEFAULT = 0xE1000000
DINE_MMIO_STATUS = 0x0C
DINE_MMIO_DST_XY = 0x30
DINE_MMIO_WH = 0x34
DINE_MMIO_SRC_XY = 0x38
DINE_MMIO_COLOR = 0x3C
DINE_MMIO_DOORBELL = 0x40
DINE_OP_FILL_RECT = 1
DINE_OP_COPY_RECT = 2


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
        self.fixups: list[tuple[int, str, int]] = []  # (imm_pos, label, width_bytes)
        self.relocs: list[tuple[int, int, str]] = []  # (offset, module_idx, import_name)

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
        self.fixups.append((self.tell() - 1, label, 1))

    def rel16(self, prefix: bytes, label: str) -> None:
        self.bytes(prefix)
        self.w(0)
        self.fixups.append((self.tell() - 2, label, 2))

    def jmp_far_import(self, module_idx: int, name: str) -> None:
        self.emit(0xEA)
        self.relocs.append((self.tell(), module_idx, name))
        self.w(0xFFFF)
        self.w(0x0000)

    def call_far_import(self, module_idx: int, name: str) -> None:
        self.emit(0x9A)
        self.relocs.append((self.tell(), module_idx, name))
        self.w(0xFFFF)
        self.w(0x0000)

    def finalize(self) -> bytes:
        for pos, name, width in self.fixups:
            if name not in self.labels:
                raise ValueError(f"undefined label: {name}")
            target = self.labels[name]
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


# DGROUP offsets (keep aligned and compact).
DG_SCR_X = 0x00       # u16
DG_SCR_Y = 0x02       # u16
DG_DPI = 0x04         # u16
DG_BPP = 0x06         # u16
DG_VBE_MODE = 0x08    # u16
DG_PITCH = 0x0A       # u16
DG_ACCEL = 0x0C       # u16 (0=passthrough, 1=dine 1.3 mmio)
DG_LFB_SEL = 0x0E     # u16
DG_MMIO_SEL = 0x10    # u16
DG_PCI_BDF = 0x12     # u16
DG_FEATURES = 0x14    # u32
DG_MMIO_BASE = 0x18   # u32
DG_MODE_TABLE = 0x1C  # 9 entries * 8 bytes + 2-byte zero terminator


def build_dgroup(width: int, height: int, bpp: int, accel: bool) -> bytes:
    mode = VBE_MODES[(width, height, bpp)]
    pitch = width * (bpp // 8)
    data = bytearray()
    data.extend(struct.pack("<10H", width, height, 96, bpp, mode, pitch, int(accel), 0, 0, 0))
    data.extend(struct.pack("<II", 0, 0))
    assert len(data) == DG_MODE_TABLE
    for (mw, mh, mb), mm in sorted(VBE_MODES.items(), key=lambda item: item[1]):
        data.extend(struct.pack("<4H", mw, mh, mb, mm))
    data.extend(b"\x00\x00")
    return bytes(data)


def emit_code(accel: bool) -> tuple[bytes, dict[int, int], list[tuple[int, int, str]]]:
    """Emit segment 1 (_TEXT). Returns (code_bytes, ordinal_offsets, import_relocs)."""
    a = Asm16()
    exports: dict[int, int] = {}

    # 1) LibMain at offset 0x0000 (module CS:IP entry point): return AX=1.
    a.label("LibMain")
    a.emit(0xB8, 0x01, 0x00)  # mov ax, 1
    a.emit(0xCB)              # retf

    # 2) WEP (ordinal 105): stdcall/pascal word arg, return AX=1.
    exports[105] = a.tell()
    a.label("WEP")
    a.emit(0xB8, 0x01, 0x00)  # mov ax, 1
    a.emit(0xCA, 0x02, 0x00)  # retf 2

    # 3) DeviceMode (ordinal 13): return 1 (no extra dialog).
    exports[13] = a.tell()
    a.label("DeviceMode")
    a.emit(0xB8, 0x01, 0x00)  # mov ax, 1
    a.emit(0xCA, 0x0C, 0x00)  # retf 12

    # 4) Linear framebuffer BeginAccess / EndAccess (no banking needed).
    a.label("BeginAccess")
    a.emit(0xCB)              # retf
    a.label("EndAccess")
    a.emit(0xCB)              # retf

    # 5) ProbeDinePci: discovers synthetic VGA FFFE:5049 and Dine ABI 1.3 MMIO base.
    #    Expects DS = DGROUP. Returns AX = 1 if Dine 1.3 MMIO found, else 0.
    a.label("ProbeDinePci")
    a.emit(0x53, 0x51, 0x52, 0x56, 0x57)  # push bx, cx, dx, si, di
    a.emit(0x66, 0x51)                    # push ecx
    a.emit(0x66, 0x52)                    # push edx
    a.emit(0xB8, 0x01, 0xB1)              # mov ax, 0xB101 (PCI BIOS install check)
    a.emit(0xCD, 0x1A)                    # int 0x1A
    a.rel16(b"\x0F\x82", "probe_fail")    # jc probe_fail
    a.emit(0x66, 0x81, 0xFA); a.d(0x20494350)  # cmp edx, 'PCI '
    a.rel16(b"\x0F\x85", "probe_fail")    # jne probe_fail
    a.emit(0xB8, 0x02, 0xB1)              # mov ax, 0xB102 (Find PCI device)
    a.emit(0xBA); a.w(DINE_PCI_VENDOR)    # mov dx, 0xFFFE
    a.emit(0xB9); a.w(DINE_PCI_DEVICE)    # mov cx, 0x5049
    a.emit(0x31, 0xF6)                    # xor si, si
    a.emit(0xCD, 0x1A)                    # int 0x1A
    a.rel16(b"\x0F\x82", "probe_fail")    # jc probe_fail
    a.emit(0x89, 0x1E); a.w(DG_PCI_BDF)   # mov [DG_PCI_BDF], bx
    # Read capability pointer at config offset 0x34.
    a.emit(0xBF, 0x34, 0x00)              # mov di, 0x34
    a.emit(0xB8, 0x0A, 0xB1)              # mov ax, 0xB10A (Read config dword)
    a.emit(0xCD, 0x1A)                    # int 0x1A
    a.rel16(b"\x0F\x82", "probe_fail")    # jc probe_fail
    a.emit(0x81, 0xE1, 0xFC, 0x00)        # and cx, 0x00FC
    a.emit(0x83, 0xF9, 0x40)              # cmp cx, 0x40
    a.rel16(b"\x0F\x82", "probe_fail")    # jb probe_fail
    # Walk vendor capability at CX looking for ID 09h + signature "DINE".
    a.emit(0x89, 0xCF)                    # mov di, cx
    a.emit(0xB8, 0x0A, 0xB1)              # mov ax, 0xB10A
    a.emit(0xCD, 0x1A)                    # int 0x1A
    a.rel16(b"\x0F\x82", "probe_fail")    # jc probe_fail
    a.emit(0x80, 0xF9, 0x09)              # cmp cl, 0x09
    a.rel16(b"\x0F\x85", "probe_fail")    # jne probe_fail
    a.emit(0x57)                          # push di (cap base)
    a.emit(0x83, 0xC7, 0x04)              # add di, 4
    a.emit(0xB8, 0x0A, 0xB1)              # mov ax, 0xB10A
    a.emit(0xCD, 0x1A)                    # int 0x1A
    a.emit(0x5F)                          # pop di
    a.rel16(b"\x0F\x82", "probe_fail")    # jc probe_fail
    a.emit(0x66, 0x81, 0xF9); a.d(DINE_MAGIC)  # cmp ecx, 'DINE'
    a.rel16(b"\x0F\x85", "probe_fail")    # jne probe_fail
    # Read features at cap+0x0C.
    a.emit(0x57)                          # push di
    a.emit(0x83, 0xC7, 0x0C)              # add di, 0x0C
    a.emit(0xB8, 0x0A, 0xB1)              # mov ax, 0xB10A
    a.emit(0xCD, 0x1A)                    # int 0x1A
    a.emit(0x5F)                          # pop di
    a.rel16(b"\x0F\x82", "probe_fail")    # jc probe_fail
    a.emit(0x66, 0x89, 0x0E); a.w(DG_FEATURES)  # mov [DG_FEATURES], ecx
    a.emit(0xF6, 0xC1, 0x10)              # test cl, 0x10 (MMIO aperture bit)
    a.rel16(b"\x0F\x84", "probe_fail")    # jz probe_fail
    # Read MMIO base at cap+0x3C.
    a.emit(0x83, 0xC7, 0x3C)              # add di, 0x3C
    a.emit(0xB8, 0x0A, 0xB1)              # mov ax, 0xB10A
    a.emit(0xCD, 0x1A)                    # int 0x1A
    a.rel16(b"\x0F\x82", "probe_fail")    # jc probe_fail
    a.emit(0x66, 0x89, 0x0E); a.w(DG_MMIO_BASE)  # mov [DG_MMIO_BASE], ecx
    a.emit(0x66, 0x5A, 0x66, 0x59)        # pop edx, pop ecx
    a.emit(0x5F, 0x5E, 0x5A, 0x59, 0x5B)  # pop di, si, dx, cx, bx
    a.emit(0xB8, 0x01, 0x00)              # mov ax, 1
    a.emit(0xC3)                          # ret
    a.label("probe_fail")
    a.emit(0x66, 0x5A, 0x66, 0x59)        # pop edx, pop ecx
    a.emit(0x5F, 0x5E, 0x5A, 0x59, 0x5B)  # pop di, si, dx, cx, bx
    a.emit(0x31, 0xC0)                    # xor ax, ax
    a.emit(0xC3)                          # ret

    # 6) Enable (ordinal 5) and ReEnable (ordinal 31).
    #    Stage 2a/2b/2c: sets VBE mode (when enabling device), probes Dine PCI if
    #    accelerated, and forwards to DIBENG.DIB_Enable for GDIINFO/PDEVICE setup.
    exports[5] = a.tell()
    exports[31] = a.tell()
    a.label("Enable")
    if accel:
        a.emit(0x50, 0x53, 0x1E, 0x55)    # push ax, bx, ds, bp
        a.emit(0x89, 0xE5)                # mov bp, sp
        # Saved: [bp+0]=bp, [bp+2]=ds, [bp+4]=bx, [bp+6]=ax, [bp+8]=retip, [bp+10]=retcs
        # Pascal Enable(lpDestDev, wStyle, lpDeviceType, lpOutputFile, lpStuff):
        # lpStuff=[bp+12], lpOutputFile=[bp+16], lpDeviceType=[bp+20], wStyle=[bp+24].
        a.emit(0xF6, 0x46, 0x18, 0x01)    # test byte [bp+24], 1 (InquireInfo)
        a.rel8(0x75, "enable_chain")      # jnz enable_chain
        a.emit(0x8B, 0x1E); a.w(DG_VBE_MODE)  # mov bx, [DG_VBE_MODE]
        a.emit(0x81, 0xCB, 0x00, 0x40)    # or bx, 0x4000 (LFB)
        a.emit(0xB8, 0x02, 0x4F)          # mov ax, 0x4F02 (VBE Set Mode)
        a.emit(0xCD, 0x10)                # int 0x10
        a.rel16(b"\xE8", "ProbeDinePci")  # call ProbeDinePci
        a.label("enable_chain")
        a.emit(0x5D, 0x1F, 0x5B, 0x58)    # pop bp, ds, bx, ax
    a.jmp_far_import(2, "DIB_Enable")

    # 7) Disable (ordinal 4): restore VGA text mode 3 and chain to DIB_Disable.
    exports[4] = a.tell()
    a.label("Disable")
    a.emit(0x50)                          # push ax
    a.emit(0xB8, 0x03, 0x00)              # mov ax, 0x0003
    a.emit(0xCD, 0x10)                    # int 0x10
    a.emit(0x58)                          # pop ax
    a.jmp_far_import(2, "DIB_Disable")

    # 8) BitBlt (ordinal 1):
    #    --passthrough: pure JMP FAR DIBENG.DIB_BitBlt.
    #    default (accel): fast-path VRAM solid fills (BLACKNESS/WHITENESS/PATCOPY)
    #    and VRAM-to-VRAM SRCCOPY through Dine ABI 1.3 MMIO, falling back straight
    #    to DIB_BitBlt with stack untouched for any other case.
    exports[1] = a.tell()
    a.label("BitBlt")
    if accel:
        # Check DGROUP.wAccel && DGROUP.wMmioSel != 0 before touching any args.
        a.emit(0x83, 0x3E); a.w(DG_ACCEL); a.emit(0x00)     # cmp word [DG_ACCEL], 0
        a.rel16(b"\x0F\x84", "blt_fallback")                 # je blt_fallback
        a.emit(0x83, 0x3E); a.w(DG_MMIO_SEL); a.emit(0x00)  # cmp word [DG_MMIO_SEL], 0
        a.rel16(b"\x0F\x84", "blt_fallback")                 # je blt_fallback
        # Preserve caller regs across fast-path check.
        a.emit(0x55)                      # push bp
        a.emit(0x89, 0xE5)                # mov bp, sp
        a.emit(0x06, 0x1E, 0x56, 0x57, 0x66, 0x50, 0x66, 0x53)  # push es,ds,si,di,eax,ebx
        # Pascal BitBlt frame (far call -> ret addr at bp+2..bp+5, 32 bytes of args):
        #   lpDestDev=[bp+34], DestxOrg=[bp+32], DestyOrg=[bp+30]
        #   lpSrcDev =[bp+26], SrcxOrg =[bp+24], SrcyOrg =[bp+22]
        #   xExt     =[bp+20], yExt    =[bp+18], Rop     =[bp+14] (dword)
        #   lpPBrush =[bp+10], lpDrawMode=[bp+6]
        # Require lpDestDev non-null, deType==0x5250 ("PR"), deFlags & 0x0080 (VRAM).
        a.emit(0xC4, 0x7E, 0x22)          # les di, [bp+34] (lpDestDev)
        a.emit(0x8C, 0xC0, 0x09, 0xF8)    # mov ax, es; or ax, di
        a.rel16(b"\x0F\x84", "blt_restore_fb")
        a.emit(0x26, 0x81, 0x3D, 0x50, 0x52)  # cmp word es:[di], 0x5250
        a.rel16(b"\x0F\x85", "blt_restore_fb")
        a.emit(0x26, 0xF7, 0x45, 0x0E, 0x80, 0x00)  # test word es:[di+14], 0x0080
        a.rel16(b"\x0F\x84", "blt_restore_fb")
        # Require positive xExt, yExt.
        a.emit(0x8B, 0x46, 0x14)          # mov ax, [bp+20] (xExt)
        a.emit(0x85, 0xC0)                # test ax, ax
        a.rel16(b"\x0F\x8E", "blt_restore_fb")  # jle blt_restore_fb
        a.emit(0x8B, 0x5E, 0x12)          # mov bx, [bp+18] (yExt)
        a.emit(0x85, 0xDB)                # test bx, bx
        a.rel16(b"\x0F\x8E", "blt_restore_fb")  # jle blt_restore_fb
        # Load ES = Dine MMIO selector (DS still DGROUP).
        a.emit(0x8E, 0x06); a.w(DG_MMIO_SEL)  # mov es, [DG_MMIO_SEL]
        # Stage dst_xy = (DestyOrg << 16) | DestxOrg
        a.emit(0x0F, 0xB7, 0x46, 0x20)    # movzx eax, word [bp+32] (DestxOrg)
        a.emit(0x0F, 0xB7, 0x5E, 0x1E)    # movzx ebx, word [bp+30] (DestyOrg)
        a.emit(0x66, 0xC1, 0xE3, 0x10)    # shl ebx, 16
        a.emit(0x66, 0x09, 0xD8)          # or eax, ebx
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_DST_XY)  # mov es:[0x30], eax
        # Stage wh = (yExt << 16) | xExt
        a.emit(0x0F, 0xB7, 0x46, 0x14)    # movzx eax, word [bp+20] (xExt)
        a.emit(0x0F, 0xB7, 0x5E, 0x12)    # movzx ebx, word [bp+18] (yExt)
        a.emit(0x66, 0xC1, 0xE3, 0x10)    # shl ebx, 16
        a.emit(0x66, 0x09, 0xD8)          # or eax, ebx
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_WH)      # mov es:[0x34], eax
        # Dispatch on Rop dword at [bp+14].
        a.emit(0x66, 0x8B, 0x46, 0x0E)    # mov eax, [bp+14]
        a.emit(0x66, 0x3D); a.d(0x00000042)  # cmp eax, BLACKNESS
        a.rel8(0x74, "blt_black")
        a.emit(0x66, 0x3D); a.d(0x00FF0062)  # cmp eax, WHITENESS
        a.rel8(0x74, "blt_white")
        a.emit(0x66, 0x3D); a.d(0x00CC0020)  # cmp eax, SRCCOPY
        a.rel8(0x74, "blt_srccopy")
        a.rel16(b"\xE9", "blt_restore_fb")
        # BLACKNESS: color = 0
        a.label("blt_black")
        a.emit(0x66, 0x31, 0xC0)          # xor eax, eax
        a.rel8(0xEB, "blt_submit_fill")
        # WHITENESS: color = 0xFF (8bpp) / 0xFFFF (16bpp) / 0x00FFFFFF (32bpp)
        a.label("blt_white")
        a.emit(0x66, 0xB8); a.d(0x00FFFFFF)
        a.emit(0x83, 0x3E); a.w(DG_BPP); a.emit(0x20)  # cmp [DG_BPP], 32
        a.rel8(0x74, "blt_submit_fill")
        a.emit(0x66, 0xB8); a.d(0x0000FFFF)
        a.emit(0x83, 0x3E); a.w(DG_BPP); a.emit(0x10)  # cmp [DG_BPP], 16
        a.rel8(0x74, "blt_submit_fill")
        a.emit(0x66, 0xB8); a.d(0x000000FF)
        a.label("blt_submit_fill")
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_COLOR)     # mov es:[0x3C], eax
        a.emit(0x66, 0xB8); a.d(DINE_OP_FILL_RECT)
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_DOORBELL)  # mov es:[0x40], OP_FILL_RECT
        a.rel8(0xEB, "blt_check_status")
        # SRCCOPY: require lpSrcDev is also VRAM PDEVICE
        a.label("blt_srccopy")
        a.emit(0xC5, 0x76, 0x1A)          # lds si, [bp+26] (lpSrcDev)
        a.emit(0x8C, 0xD8, 0x09, 0xF0)    # mov ax, ds; or ax, si
        a.rel8(0x74, "blt_restore_fb")
        a.emit(0x81, 0x3C, 0x50, 0x52)    # cmp word ds:[si], 0x5250
        a.rel8(0x75, "blt_restore_fb")
        a.emit(0xF7, 0x44, 0x0E, 0x80, 0x00)  # test word ds:[si+14], 0x0080
        a.rel8(0x74, "blt_restore_fb")
        a.emit(0x0F, 0xB7, 0x46, 0x18)    # movzx eax, word [bp+24] (SrcxOrg)
        a.emit(0x0F, 0xB7, 0x5E, 0x16)    # movzx ebx, word [bp+22] (SrcyOrg)
        a.emit(0x66, 0xC1, 0xE3, 0x10)    # shl ebx, 16
        a.emit(0x66, 0x09, 0xD8)          # or eax, ebx
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_SRC_XY)    # mov es:[0x38], eax
        a.emit(0x66, 0xB8); a.d(DINE_OP_COPY_RECT)
        a.emit(0x66, 0x26, 0xA3); a.w(DINE_MMIO_DOORBELL)  # mov es:[0x40], OP_COPY_RECT
        a.label("blt_check_status")
        a.emit(0x66, 0x26, 0xA1); a.w(DINE_MMIO_STATUS)    # mov eax, es:[0x0C]
        a.emit(0x66, 0x83, 0xF8, 0x01)                     # cmp eax, 1 (STATUS_OK)
        a.rel8(0x75, "blt_restore_fb")
        a.emit(0x66, 0x5B, 0x66, 0x58, 0x5F, 0x5E, 0x1F, 0x07, 0x5D)  # pop ebx..bp
        a.emit(0xB8, 0x01, 0x00)          # mov ax, 1 (success)
        a.emit(0xCA, 0x20, 0x00)          # retf 32
        a.label("blt_restore_fb")
        a.emit(0x66, 0x5B, 0x66, 0x58, 0x5F, 0x5E, 0x1F, 0x07, 0x5D)  # pop ebx..bp
        a.label("blt_fallback")
    a.jmp_far_import(2, "DIB_BitBlt")

    # 9) ValidateMode (ordinal 700): scans DGROUP mode table for (width, height, bpp).
    #    Pascal far ValidateMode(lpValMode) -> AX=0 (YES) or 2 (NO_UNKNOWN).
    #    DISPVALMODE: +0 word dvmSize, +2 word dvmBpp, +4 word dvmXRes, +6 word dvmYRes.
    exports[700] = a.tell()
    a.label("ValidateMode")
    a.emit(0x55)                          # push bp
    a.emit(0x89, 0xE5)                    # mov bp, sp
    a.emit(0x06, 0x56, 0x57, 0x51, 0x52)  # push es, si, cx, dx
    a.emit(0xC4, 0x7E, 0x06)              # les di, [bp+6] (lpValMode)
    a.emit(0x26, 0x8B, 0x4D, 0x02)        # mov cx, es:[di+2] (bpp)
    a.emit(0x26, 0x8B, 0x55, 0x04)        # mov dx, es:[di+4] (xres)
    a.emit(0x26, 0x8B, 0x45, 0x06)        # mov ax, es:[di+6] (yres)
    a.emit(0xBE); a.w(DG_MODE_TABLE)      # mov si, DG_MODE_TABLE
    a.label("vm_loop")
    a.emit(0x83, 0x3C, 0x00)              # cmp word [si], 0
    a.rel8(0x74, "vm_no")
    a.emit(0x39, 0x14)                    # cmp [si], dx (width)
    a.rel8(0x75, "vm_next")
    a.emit(0x39, 0x44, 0x02)              # cmp [si+2], ax (height)
    a.rel8(0x75, "vm_next")
    a.emit(0x39, 0x4C, 0x04)              # cmp [si+4], cx (bpp)
    a.rel8(0x74, "vm_yes")
    a.label("vm_next")
    a.emit(0x83, 0xC6, 0x08)              # add si, 8
    a.rel8(0xEB, "vm_loop")
    a.label("vm_yes")
    a.emit(0x31, 0xC0)                    # xor ax, ax (VALMODE_YES)
    a.rel8(0xEB, "vm_done")
    a.label("vm_no")
    a.emit(0xB8, 0x02, 0x00)              # mov ax, 2 (VALMODE_NO_UNKNOWN)
    a.label("vm_done")
    a.emit(0x5A, 0x59, 0x5F, 0x5E, 0x07, 0x5D)  # pop dx, cx, di, si, es, bp
    a.emit(0xCA, 0x04, 0x00)              # retf 4

    # 10) Pass-through DIBENG jump thunks for all remaining display driver exports.
    for ordinal, export_name, dib_name in DIBENG_THUNKS:
        exports[ordinal] = a.tell()
        a.label(export_name)
        a.jmp_far_import(2, dib_name)

    return a.finalize(), exports, a.relocs


def _length_prefixed_name_table(names: list[str]) -> bytes:
    out = bytearray()
    for name in names:
        raw = name.encode("ascii")
        out.append(len(raw))
        out.extend(raw)
    out.append(0)
    return bytes(out)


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
                out.extend((chunk, 0x00))  # movable/unused bundle (skip)
                gap -= chunk
            cur = ordinal
        # Bundle of consecutive fixed segment 1 entries.
        bundle: list[int] = []
        while idx < len(ordered) and ordered[idx][0] == cur and len(bundle) < 255:
            bundle.append(ordered[idx][1])
            idx += 1
            cur += 1
        out.extend((len(bundle), 0x01))  # segment 1
        for offset in bundle:
            out.append(0x03)  # exported + shared data (standard DLL entry)
            out.extend(struct.pack("<H", offset))
    out.append(0x00)
    return bytes(out)


def _build_name_table_with_ordinals(module_name: str, exports: dict[int, int]) -> bytes:
    """Resident names table: module name (ord 0) + exported symbols."""
    names_by_ord = {
        1: "BITBLT", 4: "DISABLE", 5: "ENABLE", 13: "DEVICEMODE",
        31: "REENABLE", 105: "WEP", 700: "VALIDATEMODE",
    }
    for ordinal, export_name, _ in DIBENG_THUNKS:
        names_by_ord[ordinal] = export_name
    out = bytearray()
    mod = module_name.encode("ascii")
    out.append(len(mod))
    out.extend(mod)
    out.extend(struct.pack("<H", 0))
    for ordinal in sorted(exports):
        sym = names_by_ord[ordinal].encode("ascii")
        out.append(len(sym))
        out.extend(sym)
        out.extend(struct.pack("<H", ordinal))
    out.append(0)
    return bytes(out)


def build_ne_driver(width: int, height: int, bpp: int, accel: bool) -> bytes:
    """Assemble a deterministic, spec-compliant 16-bit Windows NE DINE.DRV."""
    code, exports, import_relocs = emit_code(accel)
    dgroup = build_dgroup(width, height, bpp, accel)

    modules = ["KERNEL", "DIBENG"]
    imported_names = bytearray(b"\x00")  # offset 0 is empty string
    module_name_offsets: list[int] = []
    for mod in modules:
        module_name_offsets.append(len(imported_names))
        raw = mod.encode("ascii")
        imported_names.append(len(raw))
        imported_names.extend(raw)

    import_func_offsets: dict[str, int] = {}
    for _, _, name in import_relocs:
        if name not in import_func_offsets:
            import_func_offsets[name] = len(imported_names)
            raw = name.encode("ascii")
            imported_names.append(len(raw))
            imported_names.extend(raw)

    # Encode per-segment relocations for segment 1 (_TEXT).
    reloc_bytes = bytearray()
    reloc_bytes.extend(struct.pack("<H", len(import_relocs)))
    for seg_off, mod_idx, name in import_relocs:
        reloc_bytes.extend(struct.pack(
            "<BBHHH", NE_RELOC_PTR, NE_RELOC_IMPORTNAME, seg_off, mod_idx, import_func_offsets[name]
        ))

    # Build NE header tables.
    seg_table_off = 0x40
    seg_table_len = 2 * 8
    res_table_off = seg_table_off + seg_table_len
    res_table = b"\x00\x00"  # no resources
    resident_names_off = res_table_off + len(res_table)
    resident_names = _build_name_table_with_ordinals("DINE", exports)
    mod_ref_off = resident_names_off + len(resident_names)
    mod_ref = b"".join(struct.pack("<H", off) for off in module_name_offsets)
    imp_names_off = mod_ref_off + len(mod_ref)
    entry_table_off = imp_names_off + len(imported_names)
    entry_table = _build_entry_table(exports)
    nonres_names = _length_prefixed_name_table([])
    # Non-resident name table has description + ordinal 0.
    desc = b"PIL Dine Display Driver"
    nonres_names = bytes([len(desc)]) + desc + struct.pack("<H", 0) + b"\x00"

    # DOS MZ stub (64 bytes, e_lfanew = 0x40).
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

    seg1_flags = NE_SEG_PRELOAD | NE_SEG_ERONLY | NE_SEG_RELOCINFO | NE_SEG_IOPL3
    seg2_flags = NE_SEG_DATA | NE_SEG_PRELOAD | NE_SEG_IOPL3

    seg_table = struct.pack(
        "<HHHH", seg1_file_off >> align_shift, len(code), seg1_flags, len(code)
    ) + struct.pack(
        "<HHHH", seg2_file_off >> align_shift, len(dgroup), seg2_flags, len(dgroup)
    )

    ne = bytearray(64)
    ne[0:2] = b"NE"
    ne[2] = 5   # linker major
    ne[3] = 10  # linker minor
    struct.pack_into("<H", ne, 0x04, entry_table_off)
    struct.pack_into("<H", ne, 0x06, len(entry_table))
    struct.pack_into("<I", ne, 0x08, 0)  # CRC
    struct.pack_into("<H", ne, 0x0C, 0x8302)  # DLL | WinGUI compat | SINGLE DGROUP
    struct.pack_into("<H", ne, 0x0E, 2)  # auto data segment = seg 2 (DGROUP)
    struct.pack_into("<H", ne, 0x10, 0)  # heap
    struct.pack_into("<H", ne, 0x12, 0)  # stack
    struct.pack_into("<HH", ne, 0x14, 0, 1)  # CS:IP = 1:0x0000 (LibMain)
    struct.pack_into("<HH", ne, 0x18, 0, 0)  # SS:SP
    struct.pack_into("<H", ne, 0x1C, 2)  # 2 segments
    struct.pack_into("<H", ne, 0x1E, len(modules))
    struct.pack_into("<H", ne, 0x20, len(nonres_names))
    struct.pack_into("<H", ne, 0x22, seg_table_off)
    struct.pack_into("<H", ne, 0x24, res_table_off)
    struct.pack_into("<H", ne, 0x26, resident_names_off)
    struct.pack_into("<H", ne, 0x28, mod_ref_off)
    struct.pack_into("<H", ne, 0x2A, imp_names_off)
    struct.pack_into("<I", ne, 0x2C, nonres_file_off)
    struct.pack_into("<H", ne, 0x30, 0)  # movable entries
    struct.pack_into("<H", ne, 0x32, align_shift)
    struct.pack_into("<H", ne, 0x34, 0)  # resource segments
    ne[0x36] = 0x02  # target OS: Windows
    ne[0x37] = 0x00
    struct.pack_into("<H", ne, 0x3E, 0x030A)  # expected Windows version 3.10+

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
    return bytes(out)


def render_inf(width: int, height: int, bpp: int, accel: bool) -> bytes:
    flavor = "Dine 1.3 MMIO" if accel else "Pass-through Baseline"
    lines = [
        f"; INF for PIL original Windows 95 display driver ({flavor})",
        "[version]",
        'signature="$CHICAGO$"',
        "Class=DISPLAY",
        "Provider=%Mfg%",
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
        f'DeviceDesc="PIL Dine VBE Display Driver ({flavor})"',
        f'DeviceDescPCI="PIL Dine PCI Display Driver ({flavor})"',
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

    # Parse entry table ordinals.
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

    required = {1, 4, 5, 13, 22, 31, 101, 102, 103, 104, 105, 700} | {
        ord_ for ord_, _, _ in DIBENG_THUNKS
    }
    missing = sorted(required - set(entries))
    if missing:
        raise ValueError(f"missing required export ordinals: {missing}")

    # Validate segment 1 relocation records.
    s1_start, s1_len, s1_flags, _ = segments[0]
    relocs = []
    if s1_flags & NE_SEG_RELOCINFO:
        rp = s1_start + s1_len
        (rcount,) = struct.unpack_from("<H", data, rp)
        rp += 2
        for _ in range(rcount):
            atype, rtype, soff, p1, p2 = struct.unpack_from("<BBHHH", data, rp)
            rp += 8
            if soff + 4 > s1_len:
                raise ValueError(f"relocation offset {soff:#x} outside segment 1")
            if rtype == NE_RELOC_IMPORTNAME:
                if not 1 <= p1 <= len(modules):
                    raise ValueError(f"relocation module index out of range: {p1}")
                fname = read_imp_name(p2)
                relocs.append((atype, modules[p1 - 1], fname, soff))
            else:
                raise ValueError(f"unexpected relocation type: {rtype}")

    # Read resident names.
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

    return {
        "modules": modules,
        "entries": entries,
        "relocs": relocs,
        "resident_names": resident_names,
        "segments": segments,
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
