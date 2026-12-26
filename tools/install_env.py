#!/usr/bin/env python3
"""Analyze, install, and verify target-side guest environments for PIL.

Extracts only the reusable user-mode components that run on PIL's shared
runtime (dynamic linker, shared libraries, userland, and config for Tiny Linux;
upper-layer PE32 DLLs, fonts, and NLS tables for Win95), while excluding
host/kernel-coupled parts (kernels, kernel modules, device nodes, VxDs, and
builtin-shadowed core Win95 system DLLs).

Uses Python 3.10+ standard library only for ISO 9660 (+ Rock Ridge), gzip/CPIO
(newc/crc), FAT12/FAT16/FAT32 (+ VFAT LFN), and directory sources. Optional
external extractors (expand / cabextract / 7z) are used only when installing
directly from multi-cabinet Win95 installation archives.
"""
from __future__ import annotations

import argparse
from collections import Counter
from dataclasses import dataclass, field
import gzip
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
from typing import Callable, Iterable

MANIFEST_VERSION = 1

RESERVED_WIN_NAMES = {
    'CON', 'PRN', 'AUX', 'NUL',
    *(f'COM{i}' for i in range(1, 10)),
    *(f'LPT{i}' for i in range(1, 10)),
}

# Core Win32 system DLLs implemented directly as portable Rust builtins inside
# the shared Dine library. Extracting Win95's own copies into dlls/ would shadow
# the Rust builtins or pull in 16-bit/VxD internals.
BUILTIN_CORE_DLLS = {
    'kernel32.dll', 'user32.dll', 'gdi32.dll', 'advapi32.dll',
    'winmm.dll', 'ddraw.dll', 'dsound.dll', 'dplay.dll', 'dplayx.dll',
    'dciman32.dll', 'wsock32.dll', 'ws2_32.dll', 'winspool.drv',
    'mpr.dll', 'shell32.dll', 'ntdll.dll', 'gdiplus.dll',
}

LINUX_SKIP_PREFIXES = ('lib/modules/', 'dev/', 'proc/', 'sys/', 'run/', 'mnt/', 'boot/')
LINUX_MINIMAL_ETC = (
    'etc/passwd', 'etc/group', 'etc/hosts', 'etc/nsswitch.conf',
    'etc/ld.so.conf', 'etc/ld.so.cache', 'etc/profile', 'etc/resolv.conf',
)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def safe_rel_posix(raw: str) -> str | None:
    """Validate and normalize a relative POSIX path, rejecting traversal and device names."""
    s = raw.replace('\\', '/')
    while s.startswith('./'):
        s = s[2:]
    if s in ('', '.'):
        return None
    if s.startswith('/') or (len(s) >= 2 and s[1] == ':'):
        return None
    if any(ord(c) < 32 for c in s):
        return None
    parts = [p for p in s.split('/') if p not in ('', '.')]
    if not parts:
        return None
    for part in parts:
        if part == '..':
            return None
        stem = part.split('.', 1)[0].rstrip(' ').upper()
        if stem in RESERVED_WIN_NAMES:
            return None
    return '/'.join(parts)


# ---------------------------------------------------------------------------
# Binary header classifiers (pure Python)
# ---------------------------------------------------------------------------

def classify_elf(data: bytes) -> dict | None:
    if len(data) < 52 or data[:4] != b'\x7fELF':
        return None
    cls = data[4]
    endian = '<' if data[5] == 1 else '>' if data[5] == 2 else None
    if endian is None or cls not in (1, 2):
        return {'format': 'elf-invalid'}
    e_type, e_machine = struct.unpack_from(endian + 'HH', data, 16)
    interp = None
    if cls == 1 and len(data) >= 52:
        phoff = struct.unpack_from(endian + 'I', data, 28)[0]
        phentsize, phnum = struct.unpack_from(endian + 'HH', data, 42)
        if phentsize >= 32:
            for i in range(phnum):
                po = phoff + i * phentsize
                if po + 32 > len(data):
                    break
                p_type, p_offset, _, _, p_filesz = struct.unpack_from(endian + 'IIIII', data, po)
                if p_type == 3 and p_offset + p_filesz <= len(data):
                    interp = data[p_offset:p_offset + p_filesz].rstrip(b'\x00').decode('latin1', 'replace')
                    break
    return {
        'format': 'elf32' if cls == 1 else 'elf64',
        'arch': 'i386' if e_machine == 3 else 'x86_64' if e_machine == 62 else f'machine-{e_machine}',
        'type': 'exec' if e_type == 2 else 'dyn' if e_type == 3 else f'type-{e_type}',
        'interp': interp,
    }


def _rva_to_off(sections: list[tuple[int, int, int, int]], rva: int) -> int | None:
    for va, vsz, raw_off, raw_sz in sections:
        span = max(vsz, raw_sz)
        if va <= rva < va + span:
            rel = rva - va
            if rel < raw_sz:
                return raw_off + rel
    return None


def _read_cstr(data: bytes, off: int | None, limit: int = 256) -> str | None:
    if off is None or off < 0 or off >= len(data):
        return None
    end = data.find(b'\x00', off, min(len(data), off + limit))
    if end < 0:
        return None
    return data[off:end].decode('latin1', 'replace')


def classify_mz(data: bytes) -> dict | None:
    if len(data) < 0x40 or data[:2] != b'MZ':
        return None
    lfanew = struct.unpack_from('<I', data, 0x3c)[0]
    if lfanew < 0x40 or lfanew + 4 > len(data):
        return {'format': 'mz-dos'}
    sig = data[lfanew:lfanew + 4]
    if sig[:2] == b'NE':
        return {'format': 'ne16'}
    if sig[:2] in (b'LE', b'LX'):
        return {'format': 'le-vxd'}
    if sig != b'PE\x00\x00':
        return {'format': 'mz-dos'}
    coff = lfanew + 4
    if coff + 20 > len(data):
        return {'format': 'pe-truncated'}
    machine, nsec, _, _, _, opt_size, chars = struct.unpack_from('<HHIIIHH', data, coff)
    opt = coff + 20
    if opt_size < 96 or opt + opt_size > len(data):
        return {'format': 'pe-truncated'}
    magic = struct.unpack_from('<H', data, opt)[0]
    if magic == 0x020b:
        return {'format': 'pe32+', 'arch': f'machine-{machine:#x}', 'is_dll': bool(chars & 0x2000)}
    if magic != 0x010b:
        return {'format': f'pe-unknown-{magic:#x}'}
    is_dll = bool(chars & 0x2000)
    num_dirs = struct.unpack_from('<I', data, opt + 92)[0]
    imp_rva = imp_size = 0
    if num_dirs > 1 and opt + 96 + 16 <= opt + opt_size:
        imp_rva, imp_size = struct.unpack_from('<II', data, opt + 96 + 8)
    sections = []
    sec_off = opt + opt_size
    for i in range(nsec):
        s = sec_off + i * 40
        if s + 40 > len(data):
            break
        vsz, va, raw_sz, raw_off = struct.unpack_from('<IIII', data, s + 8)
        sections.append((va, vsz, raw_off, raw_sz))
    imports: list[str] = []
    if imp_rva and imp_size >= 20:
        off = _rva_to_off(sections, imp_rva)
        if off is not None:
            for _ in range(256):
                if off + 20 > len(data):
                    break
                orig_ft, _, _, name_rva, first_ft = struct.unpack_from('<IIIII', data, off)
                if orig_ft == 0 and name_rva == 0 and first_ft == 0:
                    break
                dll_name = _read_cstr(data, _rva_to_off(sections, name_rva))
                if dll_name:
                    imports.append(dll_name.lower())
                off += 20
    return {
        'format': 'pe32',
        'arch': 'i386' if machine == 0x014c else f'machine-{machine:#x}',
        'is_dll': is_dll,
        'imports': imports,
    }


def classify_bytes(data: bytes) -> dict:
    info = classify_elf(data)
    if info is not None:
        return info
    info = classify_mz(data)
    if info is not None:
        return info
    return {'format': 'data'}


# ---------------------------------------------------------------------------
# Container readers: ISO 9660 (+ Rock Ridge), gzip/CPIO, FAT12/16/32
# ---------------------------------------------------------------------------

class Iso9660Reader:
    """Minimal read-only ISO 9660 reader with Rock Ridge NM filename decoding."""

    def __init__(self, path: Path):
        self.path = path
        self.fp = path.open('rb')
        self.entries: dict[str, tuple[int, int]] = {}
        self._load()

    def close(self) -> None:
        self.fp.close()

    def __enter__(self) -> 'Iso9660Reader':
        return self

    def __exit__(self, *_: object) -> None:
        self.close()

    def _parse_susp_name(self, su: bytes) -> str | None:
        pos = 0
        parts: list[str] = []
        while pos + 4 <= len(su):
            sig = su[pos:pos + 2]
            length = su[pos + 2]
            if length < 4 or pos + length > len(su):
                break
            if sig == b'NM' and length >= 5:
                flags = su[pos + 4]
                if not (flags & 0x06):  # ignore CURRENT/PARENT flags
                    parts.append(su[pos + 5:pos + length].decode('utf-8', 'replace'))
                if not (flags & 0x01):  # no CONTINUE
                    break
            pos += length
        return ''.join(parts) if parts else None

    def _load(self) -> None:
        self.fp.seek(16 * 2048)
        pvd = self.fp.read(2048)
        if len(pvd) < 2048 or pvd[1:6] != b'CD001':
            raise ValueError(f'{self.path}: not a valid ISO 9660 image')
        root = pvd[156:156 + 34]
        root_lba = struct.unpack_from('<I', root, 2)[0]
        root_size = struct.unpack_from('<I', root, 10)[0]
        self._walk(root_lba, root_size, '')

    def _walk(self, lba: int, size: int, prefix: str) -> None:
        self.fp.seek(lba * 2048)
        data = self.fp.read(size)
        pos = 0
        while pos < len(data):
            reclen = data[pos]
            if reclen == 0:
                next_sector = ((pos // 2048) + 1) * 2048
                if next_sector <= pos:
                    break
                pos = next_sector
                continue
            rec = data[pos:pos + reclen]
            pos += reclen
            if len(rec) < 34:
                continue
            flags = rec[25]
            nlen = rec[32]
            raw_name = rec[33:33 + nlen]
            if raw_name in (b'\x00', b'\x01'):
                continue
            su_off = 33 + nlen + (1 if nlen % 2 == 0 else 0)
            rr_name = self._parse_susp_name(rec[su_off:]) if su_off < len(rec) else None
            if rr_name:
                name = rr_name
            else:
                name = raw_name.decode('latin1').split(';', 1)[0]
                if name.endswith('.'):
                    name = name[:-1]
            full = f'{prefix}/{name}' if prefix else name
            elba = struct.unpack_from('<I', rec, 2)[0]
            esize = struct.unpack_from('<I', rec, 10)[0]
            if flags & 2:
                self._walk(elba, esize, full)
            else:
                self.entries[full] = (elba, esize)

    def find_icase(self, target: str) -> str | None:
        low = target.lower().lstrip('/')
        for k in self.entries:
            if k.lower() == low:
                return k
        return None

    def read(self, entry: str) -> bytes:
        lba, size = self.entries[entry]
        self.fp.seek(lba * 2048)
        return self.fp.read(size)


@dataclass
class CpioEntry:
    path: str
    mode: int
    data: bytes = b''
    symlink_target: str | None = None

    @property
    def is_file(self) -> bool:
        return stat.S_ISREG(self.mode)

    @property
    def is_symlink(self) -> bool:
        return stat.S_ISLNK(self.mode)

    @property
    def is_dir(self) -> bool:
        return stat.S_ISDIR(self.mode)


def parse_cpio_gz(raw_bytes: bytes) -> list[CpioEntry]:
    """Parse gzip-compressed or plain newc/crc CPIO archive, resolving hardlinks."""
    if raw_bytes[:2] == b'\x1f\x8b':
        raw = gzip.decompress(raw_bytes)
    else:
        raw = raw_bytes
    pos = 0
    parsed: list[tuple[tuple[int, int, int], int, CpioEntry]] = []
    link_payloads: dict[tuple[int, int, int], bytes] = {}
    while pos + 110 <= len(raw):
        magic = raw[pos:pos + 6]
        if magic not in (b'070701', b'070702'):
            raise ValueError(f'unsupported CPIO magic {magic!r} at offset {pos}')
        ino = int(raw[pos + 6:pos + 14], 16)
        mode = int(raw[pos + 14:pos + 22], 16)
        nlink = int(raw[pos + 38:pos + 46], 16)
        filesize = int(raw[pos + 54:pos + 62], 16)
        devmajor = int(raw[pos + 62:pos + 70], 16)
        devminor = int(raw[pos + 70:pos + 78], 16)
        namesize = int(raw[pos + 94:pos + 102], 16)
        name_start = pos + 110
        name = raw[name_start:name_start + namesize - 1].decode('utf-8', 'replace')
        data_start = (name_start + namesize + 3) & ~3
        data_end = data_start + filesize
        pos = (data_end + 3) & ~3
        if name == 'TRAILER!!!':
            break
        data = raw[data_start:data_end]
        key = (devmajor, devminor, ino)
        if stat.S_ISREG(mode) and nlink > 1 and filesize > 0:
            link_payloads[key] = data
        symlink_target = data.decode('utf-8', 'replace') if stat.S_ISLNK(mode) else None
        parsed.append((key, nlink, CpioEntry(path=name, mode=mode, data=data, symlink_target=symlink_target)))

    entries: list[CpioEntry] = []
    for key, nlink, entry in parsed:
        if entry.is_file and nlink > 1 and len(entry.data) == 0 and key in link_payloads:
            entry.data = link_payloads[key]
        entries.append(entry)
    return entries


class FatImageReader:
    """Read-only FAT12/FAT16/FAT32 reader with MBR and VFAT LFN support."""

    def __init__(self, path: Path):
        self.path = path
        self.fp = path.open('rb')
        self.part_lba = 0
        self.bps = 512
        self.spc = 1
        self.rsvd = 1
        self.nfats = 2
        self.root_ents = 0
        self.spf = 0
        self.fat32 = False
        self.fat12 = False
        self.root_cluster = 0
        self.fat_off = 0
        self.data_off = 0
        self.root_sectors = 0
        self.fat = b''
        self._load()

    def close(self) -> None:
        self.fp.close()

    def __enter__(self) -> 'FatImageReader':
        return self

    def __exit__(self, *_: object) -> None:
        self.close()

    def _load(self) -> None:
        self.fp.seek(0)
        mbr = self.fp.read(512)
        if len(mbr) < 512:
            raise ValueError(f'{self.path}: truncated disk image')
        if mbr[510:512] == b'\x55\xaa':
            for i in range(4):
                ptype = mbr[446 + i * 16 + 4]
                lba = struct.unpack_from('<I', mbr, 446 + i * 16 + 8)[0]
                if ptype in (0x01, 0x04, 0x06, 0x0b, 0x0c, 0x0e) and lba > 0:
                    self.part_lba = lba
                    break
        self.fp.seek(self.part_lba * 512)
        bpb = self.fp.read(512)
        if len(bpb) < 512:
            raise ValueError(f'{self.path}: truncated FAT BPB')
        self.bps = struct.unpack_from('<H', bpb, 11)[0]
        self.spc = bpb[13]
        self.rsvd = struct.unpack_from('<H', bpb, 14)[0]
        self.nfats = bpb[16]
        self.root_ents = struct.unpack_from('<H', bpb, 17)[0]
        tot16 = struct.unpack_from('<H', bpb, 19)[0]
        spf16 = struct.unpack_from('<H', bpb, 22)[0]
        tot32 = struct.unpack_from('<I', bpb, 32)[0]
        spf32 = struct.unpack_from('<I', bpb, 36)[0]
        if self.bps not in (512, 1024, 2048, 4096) or self.spc == 0:
            raise ValueError(f'{self.path}: invalid FAT geometry')
        self.fat32 = spf16 == 0
        self.spf = spf32 if self.fat32 else spf16
        self.fat_off = (self.part_lba * 512) + self.rsvd * self.bps
        self.root_sectors = ((self.root_ents * 32) + (self.bps - 1)) // self.bps
        self.data_off = self.fat_off + self.nfats * self.spf * self.bps + self.root_sectors * self.bps
        total_sectors = tot32 if tot16 == 0 else tot16
        data_sectors = total_sectors - (self.rsvd + self.nfats * self.spf + self.root_sectors)
        clusters = data_sectors // self.spc
        self.fat12 = (not self.fat32) and clusters < 4085
        self.root_cluster = struct.unpack_from('<I', bpb, 44)[0] if self.fat32 else 0
        self.fp.seek(self.fat_off)
        self.fat = self.fp.read(self.spf * self.bps)

    def _next_cluster(self, c: int) -> int | None:
        if self.fat32:
            if c * 4 + 4 > len(self.fat):
                return None
            v = struct.unpack_from('<I', self.fat, c * 4)[0] & 0x0fffffff
            return None if v >= 0x0ffffff8 or v < 2 else v
        if self.fat12:
            off = c + c // 2
            if off + 2 > len(self.fat):
                return None
            w = struct.unpack_from('<H', self.fat, off)[0]
            v = (w >> 4) if (c & 1) else (w & 0x0fff)
            return None if v >= 0x0ff8 or v < 2 else v
        if c * 2 + 2 > len(self.fat):
            return None
        v = struct.unpack_from('<H', self.fat, c * 2)[0]
        return None if v >= 0xfff8 or v < 2 else v

    def read_chain(self, cluster: int, size: int | None = None) -> bytes:
        out = bytearray()
        seen: set[int] = set()
        c: int | None = cluster
        unit = self.spc * self.bps
        while c is not None and c not in seen:
            seen.add(c)
            self.fp.seek(self.data_off + (c - 2) * unit)
            out.extend(self.fp.read(unit))
            if size is not None and len(out) >= size:
                return bytes(out[:size])
            c = self._next_cluster(c)
        return bytes(out[:size]) if size is not None else bytes(out)

    def _parse_dir(self, raw: bytes) -> list[tuple[str, int, int, int]]:
        entries: list[tuple[str, int, int, int]] = []
        lfn_parts: list[tuple[int, str]] = []
        for off in range(0, len(raw), 32):
            e = raw[off:off + 32]
            if len(e) < 32 or e[0] == 0:
                break
            if e[0] == 0xe5:
                lfn_parts.clear()
                continue
            attr = e[11]
            if attr == 0x0f:
                seq = e[0]
                if seq & 0x40:
                    lfn_parts.clear()
                raw_chars = e[1:11] + e[14:26] + e[28:32]
                chunk = raw_chars.decode('utf-16le', 'replace').split('\x00', 1)[0]
                lfn_parts.append((seq & 0x1f, chunk))
                continue
            if attr & 0x08:  # volume label
                lfn_parts.clear()
                continue
            if lfn_parts:
                lfn_parts.sort(key=lambda x: x[0])
                name = ''.join(p for _, p in lfn_parts)
                lfn_parts.clear()
            else:
                stem = e[0:8].decode('latin1').rstrip(' ')
                ext = e[8:11].decode('latin1').rstrip(' ')
                name = f'{stem}.{ext}' if ext else stem
            if name in ('.', '..'):
                continue
            hi = struct.unpack_from('<H', e, 20)[0] if self.fat32 else 0
            lo = struct.unpack_from('<H', e, 26)[0]
            cl = (hi << 16) | lo
            sz = struct.unpack_from('<I', e, 28)[0]
            entries.append((name, attr, cl, sz))
        return entries

    def list_dir(self, path_parts: Iterable[str]) -> list[tuple[str, int, int, int]]:
        if self.fat32:
            raw = self.read_chain(self.root_cluster)
        else:
            self.fp.seek(self.fat_off + self.nfats * self.spf * self.bps)
            raw = self.fp.read(self.root_sectors * self.bps)
        ents = self._parse_dir(raw)
        for part in path_parts:
            target = part.upper()
            match = next((e for e in ents if e[0].upper() == target and (e[1] & 0x10)), None)
            if match is None:
                return []
            ents = self._parse_dir(self.read_chain(match[2]))
        return ents


# ---------------------------------------------------------------------------
# Generic file record emitted by source loaders
# ---------------------------------------------------------------------------

@dataclass
class SourceItem:
    rel_path: str
    data: bytes
    classification: dict = field(default_factory=dict)


@dataclass
class EnvPlan:
    kind: str
    profile: str
    source: str
    items: list[SourceItem] = field(default_factory=list)
    symlinks: list[dict[str, str]] = field(default_factory=list)
    skipped: Counter[str] = field(default_factory=Counter)
    skipped_builtin_core: list[str] = field(default_factory=list)
    optional_tcz: list[str] = field(default_factory=list)
    builtin_imports: Counter[str] = field(default_factory=Counter)
    guest_imports: Counter[str] = field(default_factory=Counter)
    notes: list[str] = field(default_factory=list)


def detect_kind(source: Path) -> str:
    low = source.name.lower()
    if low.endswith('.gz') or low.endswith('.cpio'):
        return 'tiny-linux'
    if low.endswith('.iso'):
        with Iso9660Reader(source) as iso:
            for k in iso.entries:
                kl = k.lower()
                if kl.endswith('/core.gz') or kl.endswith('/tinycore.gz') or kl == 'core.gz':
                    return 'tiny-linux'
                if kl.endswith('.cab') or '/win95/' in kl or kl.startswith('win95/'):
                    return 'win95'
        raise ValueError(f'cannot auto-detect guest kind for {source}; pass --kind tiny-linux|win95')
    if low.endswith(('.img', '.ima')):
        with FatImageReader(source) as fat:
            root_names = {n.upper() for n, a, _, _ in fat.list_dir([]) if a & 0x10}
            if 'WINDOWS' in root_names or 'WINNT' in root_names:
                return 'win95'
        raise ValueError(f'cannot auto-detect guest kind for {source}; pass --kind tiny-linux|win95')
    if source.is_dir():
        children = {p.name.lower() for p in source.iterdir()}
        if 'system' in children or 'system32' in children or 'windows' in children:
            return 'win95'
        if 'lib' in children or 'etc' in children or 'bin' in children:
            return 'tiny-linux'
    raise ValueError(f'cannot auto-detect guest kind for {source}; pass --kind tiny-linux|win95')


# ---------------------------------------------------------------------------
# Tiny Linux planning
# ---------------------------------------------------------------------------

def _load_linux_entries(source: Path) -> tuple[list[CpioEntry], list[str], list[str]]:
    optional_tcz: list[str] = []
    notes: list[str] = []
    low = source.name.lower()
    if low.endswith('.iso'):
        with Iso9660Reader(source) as iso:
            initrd = None
            for k in iso.entries:
                kl = k.lower()
                if kl.endswith('/core.gz') or kl.endswith('/tinycore.gz') or kl in ('core.gz', 'tinycore.gz'):
                    initrd = k
                if kl.endswith('.tcz'):
                    optional_tcz.append(k)
            if initrd is None:
                raise ValueError(f'{source}: no initramfs (core.gz / tinycore.gz) found in ISO')
            notes.append(f'initramfs: {initrd}')
            raw = iso.read(initrd)
            return parse_cpio_gz(raw), sorted(optional_tcz), notes
    if low.endswith(('.gz', '.cpio')):
        return parse_cpio_gz(source.read_bytes()), optional_tcz, notes
    if source.is_dir():
        entries: list[CpioEntry] = []
        for root, dirs, files in os.walk(source, followlinks=False):
            rel_root = Path(root).relative_to(source)
            for name in (*dirs, *files):
                p = Path(root) / name
                rel = (rel_root / name).as_posix()
                if p.is_symlink():
                    entries.append(CpioEntry(path=rel, mode=stat.S_IFLNK | 0o777, symlink_target=os.readlink(p)))
                elif p.is_file():
                    entries.append(CpioEntry(path=rel, mode=stat.S_IFREG | 0o755, data=p.read_bytes()))
        return entries, optional_tcz, notes
    raise ValueError(f'unsupported Tiny Linux source: {source}')


def _resolve_cpio_symlink(link_path: str, symlink_map: dict[str, str], files_map: dict[str, bytes]) -> tuple[bytes | None, str | None]:
    cur = link_path
    seen: set[str] = set()
    for _ in range(16):
        if cur in seen:
            return None, None
        seen.add(cur)
        target = symlink_map.get(cur)
        if target is None:
            data = files_map.get(cur)
            return (data, cur) if data is not None else (None, None)
        if target.startswith('/'):
            resolved = str(PurePosixPath(target.lstrip('/')))
        else:
            parent = PurePosixPath(cur).parent
            resolved = str(PurePosixPath(os.path.normpath(str(parent / target)).replace('\\', '/')))
        norm = safe_rel_posix(resolved)
        if norm is None:
            return None, None
        cur = norm
    return None, None


def _linux_want(rel: str, profile: str) -> str | None:
    if any(rel.startswith(p) for p in LINUX_SKIP_PREFIXES):
        if rel.startswith('lib/modules/'):
            return 'kernel_module'
        if rel.startswith('dev/'):
            return 'device_node'
        if rel.startswith('boot/'):
            return 'boot_kernel'
        return 'virtual_mount'
    if rel.endswith(('.ko', '.ko.gz')):
        return 'kernel_module'
    if profile == 'minimal':
        ok = (
            rel.startswith('lib/ld-linux')
            or (rel.startswith('lib/') and '.so' in rel)
            or (rel.startswith('usr/lib/') and '.so' in rel)
            or rel in LINUX_MINIMAL_ETC
            or rel == 'bin/busybox'
            or rel == 'bin/sh'
            or (rel.startswith('etc/') and 'release' in rel)
        )
        return None if ok else 'outside_minimal_profile'
    if profile == 'standard':
        ok = (
            rel.startswith(('lib/', 'usr/lib/', 'bin/', 'usr/bin/', 'sbin/', 'etc/'))
            and not rel.startswith('sbin/udev')
        )
        return None if ok else 'outside_standard_profile'
    # full: everything except kernel/modules/dev/boot/virtual mounts
    return None


def plan_tiny_linux(source: Path, profile: str, symlinks_mode: str) -> EnvPlan:
    entries, optional_tcz, notes = _load_linux_entries(source)
    plan = EnvPlan(kind='tiny-linux', profile=profile, source=source.name, optional_tcz=optional_tcz, notes=notes)

    files_map: dict[str, bytes] = {}
    symlink_map: dict[str, str] = {}
    for ent in entries:
        rel = safe_rel_posix(ent.path)
        if rel is None:
            if ent.path not in ('.', './', ''):
                plan.skipped['unsafe_path'] += 1
            continue
        if ent.is_symlink and ent.symlink_target is not None:
            symlink_map[rel] = ent.symlink_target
        elif ent.is_file:
            files_map[rel] = ent.data
        elif not ent.is_dir:
            plan.skipped['special_node'] += 1

    included: dict[str, SourceItem] = {}
    for rel, data in sorted(files_map.items()):
        reason = _linux_want(rel, profile)
        if reason is not None:
            plan.skipped[reason] += 1
            continue
        included[rel] = SourceItem(rel_path=rel, data=data, classification=classify_bytes(data))

    for link, target in sorted(symlink_map.items()):
        reason = _linux_want(link, profile)
        if reason is not None:
            continue
        plan.symlinks.append({'link': link, 'target': target})
        if symlinks_mode == 'copy' and link not in included:
            data, _ = _resolve_cpio_symlink(link, symlink_map, files_map)
            if data is not None:
                included[link] = SourceItem(rel_path=link, data=data, classification=classify_bytes(data))

    plan.items = [included[k] for k in sorted(included)]
    return plan


# ---------------------------------------------------------------------------
# Win95 planning (hybrid: skip builtin core DLLs & VxDs; extract PE32 DLLs)
# ---------------------------------------------------------------------------

def _classify_win95_file(
    rel_name: str,
    data: bytes,
    profile: str,
    include_win16: bool,
    plan: EnvPlan,
) -> SourceItem | None:
    low = rel_name.rsplit('/', 1)[-1].lower()
    ext = Path(low).suffix
    if ext in ('.vxd', '.386'):
        plan.skipped['vxd_driver'] += 1
        return None
    if ext in ('.ttf', '.fon'):
        if profile in ('standard', 'full'):
            return SourceItem(rel_path=f'fonts/{low}', data=data, classification={'format': 'font'})
        plan.skipped['outside_minimal_profile'] += 1
        return None
    if ext == '.nls':
        if profile in ('standard', 'full'):
            return SourceItem(rel_path=f'nls/{low}', data=data, classification={'format': 'nls'})
        plan.skipped['outside_minimal_profile'] += 1
        return None
    if ext not in ('.dll', '.drv', '.ocx', '.acm'):
        plan.skipped['non_library'] += 1
        return None
    info = classify_bytes(data)
    fmt = info.get('format')
    if fmt == 'le-vxd':
        plan.skipped['vxd_driver'] += 1
        return None
    if fmt == 'ne16':
        if include_win16:
            return SourceItem(rel_path=f'win16/{low}', data=data, classification=info)
        plan.skipped['win16_ne'] += 1
        return None
    if fmt != 'pe32' or info.get('arch') != 'i386' or not info.get('is_dll'):
        plan.skipped['non_pe32_dll'] += 1
        return None
    if low in BUILTIN_CORE_DLLS:
        plan.skipped['builtin_core_dll'] += 1
        if low not in plan.skipped_builtin_core:
            plan.skipped_builtin_core.append(low)
        return None
    for imp in info.get('imports', []):
        imp_norm = imp if imp.endswith('.dll') else f'{imp}.dll'
        if imp_norm in BUILTIN_CORE_DLLS:
            plan.builtin_imports[imp_norm] += 1
        else:
            plan.guest_imports[imp_norm] += 1
    return SourceItem(rel_path=f'dlls/{low}', data=data, classification=info)


def _iter_win95_fat_files(fat: FatImageReader) -> Iterable[tuple[str, bytes]]:
    for subdir in (['WINDOWS', 'SYSTEM'], ['WINDOWS', 'FONTS'], ['WINDOWS', 'SYSTEM32']):
        for name, attr, cl, sz in fat.list_dir(subdir):
            if attr & 0x10 or cl < 2 or sz == 0:
                continue
            yield f'{"/".join(subdir)}/{name}', fat.read_chain(cl, sz)


def _extract_cabs(cab_paths: list[Path], out_dir: Path) -> bool:
    cabextract = shutil.which('cabextract')
    sevenz = shutil.which('7z')
    expand = shutil.which('expand')
    if cabextract:
        subprocess.run([cabextract, '-q', '-d', str(out_dir), *(str(p) for p in cab_paths)], check=True)
        return True
    if sevenz:
        for p in cab_paths:
            subprocess.run([sevenz, 'x', '-y', f'-o{out_dir}', str(p)],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
        return True
    if expand and os.name == 'nt':
        for p in cab_paths:
            subprocess.run([expand, '-F:*', str(p), str(out_dir)],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
        return True
    return False


def plan_win95(source: Path, profile: str, include_win16: bool, analyze_only: bool) -> EnvPlan:
    plan = EnvPlan(kind='win95', profile=profile, source=source.name)
    seen_dest: dict[str, SourceItem] = {}

    def ingest(rel_name: str, data: bytes) -> None:
        item = _classify_win95_file(rel_name, data, profile, include_win16, plan)
        if item is not None and item.rel_path not in seen_dest:
            seen_dest[item.rel_path] = item

    low = source.name.lower()
    if low.endswith(('.img', '.ima')):
        with FatImageReader(source) as fat:
            for rel_name, data in _iter_win95_fat_files(fat):
                ingest(rel_name, data)
    elif low.endswith('.iso'):
        with Iso9660Reader(source) as iso:
            cabs = sorted(k for k in iso.entries if k.lower().endswith('.cab'))
            loose = sorted(k for k in iso.entries if Path(k.lower()).suffix in ('.dll', '.drv', '.ttf', '.fon', '.nls'))
            for k in loose:
                ingest(k, iso.read(k))
            if cabs:
                has_tool = bool(shutil.which('cabextract') or shutil.which('7z') or (os.name == 'nt' and shutil.which('expand')))
                plan.notes.append(f'found {len(cabs)} CAB archive(s); extractor available: {has_tool}')
                if not analyze_only:
                    if not has_tool:
                        raise RuntimeError(
                            'Win95 ISO contains CAB archives and no CAB extractor (cabextract, 7z, or Windows expand) was found. '
                            'Use an installed FAT .img or extracted directory instead (zero external tools required).'
                        )
                    with tempfile.TemporaryDirectory(prefix='pil-cab-') as tmp:
                        tmp_path = Path(tmp)
                        cab_dir = tmp_path / 'cabs'
                        ext_dir = tmp_path / 'out'
                        cab_dir.mkdir()
                        ext_dir.mkdir()
                        cab_files: list[Path] = []
                        for k in cabs:
                            # Prefer the core Win95 cabinet directory to keep extraction fast and clean.
                            if '/win95/' in k.lower() or k.lower().startswith('win95/'):
                                dst = cab_dir / Path(k).name
                                dst.write_bytes(iso.read(k))
                                cab_files.append(dst)
                        if not cab_files:
                            for k in cabs:
                                dst = cab_dir / Path(k).name
                                dst.write_bytes(iso.read(k))
                                cab_files.append(dst)
                        _extract_cabs(cab_files, ext_dir)
                        for p in sorted(ext_dir.rglob('*')):
                            if p.is_file():
                                ingest(p.relative_to(ext_dir).as_posix(), p.read_bytes())
    elif source.is_dir():
        for p in sorted(source.rglob('*')):
            if p.is_file():
                ingest(p.relative_to(source).as_posix(), p.read_bytes())
    else:
        raise ValueError(f'unsupported Win95 source: {source}')

    plan.skipped_builtin_core.sort()
    plan.items = [seen_dest[k] for k in sorted(seen_dest)]
    return plan


# ---------------------------------------------------------------------------
# Activation scripts, manifest, install, check
# ---------------------------------------------------------------------------

def write_activation_scripts(dest: Path, kind: str) -> None:
    if kind == 'win95':
        env_sh = (
            '#!/bin/sh\n'
            '_PIL_ENV_DIR="$(cd "$(dirname "$0")" && pwd)"\n'
            'export PIL_WIN32_DLL_PATH="$_PIL_ENV_DIR/dlls"\n'
        )
        env_ps1 = (
            '$env:PIL_WIN32_DLL_PATH = Join-Path $PSScriptRoot "dlls"\n'
        )
        env_cmd = (
            '@echo off\r\n'
            'set "PIL_WIN32_DLL_PATH=%~dp0dlls"\r\n'
        )
    else:
        env_sh = (
            '#!/bin/sh\n'
            '_PIL_ENV_DIR="$(cd "$(dirname "$0")" && pwd)"\n'
            'export PIL_LINUX_SYSROOT="$_PIL_ENV_DIR"\n'
        )
        env_ps1 = (
            '$env:PIL_LINUX_SYSROOT = $PSScriptRoot\n'
        )
        env_cmd = (
            '@echo off\r\n'
            'set "PIL_LINUX_SYSROOT=%~dp0"\r\n'
        )
    (dest / 'env.sh').write_text(env_sh, encoding='utf-8', newline='\n')
    (dest / 'env.ps1').write_text(env_ps1, encoding='utf-8', newline='\n')
    (dest / 'env.cmd').write_text(env_cmd, encoding='utf-8', newline='\r\n')


def install_plan(plan: EnvPlan, dest: Path, symlinks_mode: str, force: bool, dry_run: bool) -> dict:
    total_bytes = sum(len(i.data) for i in plan.items)
    summary = {
        'kind': plan.kind,
        'profile': plan.profile,
        'files': len(plan.items),
        'total_bytes': total_bytes,
        'symlinks': len(plan.symlinks),
        'symlinks_mode': symlinks_mode,
        'skipped': dict(sorted(plan.skipped.items())),
        'skipped_builtin_core_count': len(plan.skipped_builtin_core),
        'optional_tcz_count': len(plan.optional_tcz),
        'dry_run': dry_run,
    }
    if dry_run:
        return summary
    if dest.exists() and any(dest.iterdir()) and not force:
        raise FileExistsError(f'destination {dest} already exists and is not empty; pass --force to overwrite')
    if dest.exists() and force:
        shutil.rmtree(dest)
    dest.mkdir(parents=True, exist_ok=True)

    manifest_files: list[dict] = []
    for item in plan.items:
        norm = safe_rel_posix(item.rel_path)
        if norm is None:
            raise ValueError(f'refusing unsafe destination path: {item.rel_path!r}')
        out_path = dest.joinpath(*norm.split('/'))
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_bytes(item.data)
        manifest_files.append({
            'path': norm,
            'size': len(item.data),
            'sha256': sha256_bytes(item.data),
            'format': item.classification.get('format', 'data'),
        })

    if plan.symlinks:
        (dest / 'symlinks.json').write_text(json.dumps(plan.symlinks, indent=2) + '\n', encoding='utf-8')
        if symlinks_mode == 'auto':
            for entry in plan.symlinks:
                link_rel = safe_rel_posix(entry['link'])
                if link_rel is None:
                    continue
                link_path = dest.joinpath(*link_rel.split('/'))
                if link_path.exists() or link_path.is_symlink():
                    continue
                link_path.parent.mkdir(parents=True, exist_ok=True)
                try:
                    os.symlink(entry['target'], link_path)
                except OSError:
                    # Fallback cleanly to copying when symlinks are unavailable.
                    target_norm = safe_rel_posix(entry['target'].lstrip('/'))
                    if target_norm:
                        cand = (link_path.parent / entry['target']).resolve() if not entry['target'].startswith('/') else (dest / target_norm).resolve()
                        if cand.is_file() and str(cand).startswith(str(dest.resolve())):
                            shutil.copy2(cand, link_path)

    write_activation_scripts(dest, plan.kind)
    manifest = {
        'manifest_version': MANIFEST_VERSION,
        'kind': plan.kind,
        'profile': plan.profile,
        'source_name': plan.source,
        'symlinks_mode': symlinks_mode,
        'total_bytes': total_bytes,
        'files': manifest_files,
        'skipped': dict(sorted(plan.skipped.items())),
        'skipped_builtin_core': plan.skipped_builtin_core,
        'optional_tcz': plan.optional_tcz,
        'builtin_imports': dict(plan.builtin_imports.most_common(32)),
        'guest_imports': dict(plan.guest_imports.most_common(32)),
        'notes': plan.notes,
    }
    (dest / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n', encoding='utf-8')
    return summary


def check_env(env_dir: Path) -> int:
    manifest_path = env_dir / 'manifest.json'
    if not manifest_path.is_file():
        print(f'ERROR: missing {manifest_path}', file=sys.stderr)
        return 1
    manifest = json.loads(manifest_path.read_text(encoding='utf-8'))
    kind = manifest.get('kind')
    errors: list[str] = []
    warnings: list[str] = []

    for rec in manifest.get('files', []):
        rel = safe_rel_posix(rec['path'])
        if rel is None:
            errors.append(f'unsafe path in manifest: {rec["path"]}')
            continue
        p = env_dir.joinpath(*rel.split('/'))
        if not p.is_file():
            errors.append(f'missing file: {rel}')
            continue
        actual_hash = sha256_bytes(p.read_bytes())
        if actual_hash != rec['sha256']:
            errors.append(f'SHA-256 mismatch: {rel}')
        if kind == 'win95' and rel.startswith('dlls/'):
            fname = rel.rsplit('/', 1)[-1].lower()
            if fname in BUILTIN_CORE_DLLS:
                errors.append(f'builtin-shadowing core DLL present in dlls/: {fname}')

    if kind == 'tiny-linux':
        paths = {rec['path'] for rec in manifest.get('files', [])}
        if not any(p.startswith('lib/ld-linux') for p in paths):
            warnings.append('no lib/ld-linux* dynamic linker found')
        if not any(p.startswith('lib/libc.so') for p in paths):
            warnings.append('no lib/libc.so* found')

    for w in warnings:
        print(f'WARNING: {w}', file=sys.stderr)
    if errors:
        for e in errors:
            print(f'ERROR: {e}', file=sys.stderr)
        return 1
    print(f'OK: {kind} environment ({len(manifest.get("files", []))} files, {manifest.get("total_bytes", 0)} bytes)')
    return 0


def build_plan(source: Path, kind: str, profile: str, symlinks_mode: str, include_win16: bool, analyze_only: bool) -> EnvPlan:
    resolved_kind = detect_kind(source) if kind == 'auto' else kind
    if resolved_kind == 'tiny-linux':
        return plan_tiny_linux(source, profile, symlinks_mode)
    if resolved_kind == 'win95':
        return plan_win95(source, profile, include_win16, analyze_only)
    raise ValueError(f'unknown environment kind: {resolved_kind}')


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='cmd', required=True)

    p_an = sub.add_parser('analyze', help='Analyze a guest media source without writing files')
    p_an.add_argument('source', type=Path)
    p_an.add_argument('--kind', choices=('auto', 'tiny-linux', 'win95'), default='auto')
    p_an.add_argument('--profile', choices=('minimal', 'standard', 'full'), default='standard')
    p_an.add_argument('--symlinks', choices=('auto', 'copy', 'manifest'), default='copy')
    p_an.add_argument('--include-win16', action='store_true')
    p_an.add_argument('--json', action='store_true')

    p_in = sub.add_parser('install', help='Extract a portable target-side guest environment')
    p_in.add_argument('source', type=Path)
    p_in.add_argument('--dest', type=Path, required=True)
    p_in.add_argument('--kind', choices=('auto', 'tiny-linux', 'win95'), default='auto')
    p_in.add_argument('--profile', choices=('minimal', 'standard', 'full'), default='standard')
    p_in.add_argument('--symlinks', choices=('auto', 'copy', 'manifest'), default='copy')
    p_in.add_argument('--include-win16', action='store_true')
    p_in.add_argument('--dry-run', action='store_true')
    p_in.add_argument('-f', '--force', action='store_true')

    p_ck = sub.add_parser('check', help='Verify an installed guest environment manifest and hashes')
    p_ck.add_argument('env_dir', type=Path)

    args = parser.parse_args(argv)
    if args.cmd == 'check':
        return check_env(args.env_dir)

    source = args.source.resolve(strict=True)
    if args.cmd == 'analyze':
        plan = build_plan(source, args.kind, args.profile, args.symlinks, args.include_win16, analyze_only=True)
        out = {
            'kind': plan.kind,
            'profile': plan.profile,
            'source': plan.source,
            'extract_files': len(plan.items),
            'extract_bytes': sum(len(i.data) for i in plan.items),
            'symlinks': len(plan.symlinks),
            'skipped': dict(sorted(plan.skipped.items())),
            'skipped_builtin_core': plan.skipped_builtin_core,
            'optional_tcz_count': len(plan.optional_tcz),
            'top_builtin_imports': dict(plan.builtin_imports.most_common(12)),
            'top_guest_imports': dict(plan.guest_imports.most_common(12)),
            'notes': plan.notes,
        }
        if args.json:
            print(json.dumps(out, indent=2))
        else:
            print(f'Kind: {out["kind"]} (profile: {out["profile"]})')
            print(f'Extract: {out["extract_files"]} files ({out["extract_bytes"]:,} bytes), {out["symlinks"]} symlinks')
            if out['skipped']:
                print('Skipped:', ', '.join(f'{k}={v}' for k, v in out['skipped'].items()))
            if out['skipped_builtin_core']:
                print('Builtin core DLLs kept in Rust:', ', '.join(out['skipped_builtin_core']))
            if out['optional_tcz_count']:
                print(f'Optional TCZ extensions inventoried: {out["optional_tcz_count"]}')
            if out['top_builtin_imports']:
                print('Top builtin imports:', ', '.join(f'{k}={v}' for k, v in out['top_builtin_imports'].items()))
            for note in out['notes']:
                print(f'Note: {note}')
        return 0

    plan = build_plan(source, args.kind, args.profile, args.symlinks, args.include_win16, analyze_only=args.dry_run)
    summary = install_plan(plan, args.dest, args.symlinks, args.force, args.dry_run)
    print(json.dumps(summary, indent=2))
    return 0


if __name__ == '__main__':
    try:
        raise SystemExit(main())
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as exc:
        print(f'install_env: {exc}', file=sys.stderr)
        raise SystemExit(1)
