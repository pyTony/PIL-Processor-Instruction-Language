#!/usr/bin/env python3
"""Verify tools/install_env.py using original synthetic ISO/CPIO and FAT16 fixtures."""
from __future__ import annotations

import gzip
import json
from pathlib import Path
import stat
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TOOL = ROOT / 'tools' / 'install_env.py'


def run_tool(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(TOOL), *args],
        cwd=ROOT,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )


def make_elf32(e_type: int = 2, interp: bytes | None = None) -> bytes:
    buf = bytearray(128)
    buf[0:4] = b'\x7fELF'
    buf[4] = 1  # ELFCLASS32
    buf[5] = 1  # ELFDATA2LSB
    buf[6] = 1
    struct.pack_into('<HHIIIIIHHH', buf, 16, e_type, 3, 1, 0x08048000, 52, 0, 0, 52, 32, 1 if interp else 0)
    if interp is not None:
        raw = interp + b'\x00'
        struct.pack_into('<IIIIIIII', buf, 52, 3, 96, 0, 0, len(raw), len(raw), 4, 1)
        buf[96:96 + len(raw)] = raw
    return bytes(buf)


def make_pe32_dll(imports: list[str] | None = None) -> bytes:
    buf = bytearray(0x400)
    buf[0:2] = b'MZ'
    struct.pack_into('<I', buf, 0x3c, 0x40)
    buf[0x40:0x44] = b'PE\x00\x00'
    struct.pack_into('<HHIIIHH', buf, 0x44, 0x014c, 1, 0, 0, 0, 224, 0x2102)
    opt = 0x58
    struct.pack_into('<H', buf, opt, 0x010b)
    struct.pack_into('<I', buf, opt + 28, 0x10000000)
    struct.pack_into('<I', buf, opt + 56, 0x3000)
    struct.pack_into('<I', buf, opt + 60, 0x200)
    struct.pack_into('<I', buf, opt + 92, 16)
    idata = bytearray()
    if imports:
        desc_len = (len(imports) + 1) * 20
        idata.extend(b'\x00' * desc_len)
        for i, dll_name in enumerate(imports):
            name_rva = 0x1000 + len(idata)
            idata.extend(dll_name.encode('ascii') + b'\x00')
            struct.pack_into('<II', idata, i * 20 + 12, name_rva, 0x1000 + desc_len)
        struct.pack_into('<II', buf, opt + 96 + 8, 0x1000, len(idata))
    sh = opt + 224
    struct.pack_into('<IIIII', buf, sh + 8, max(len(idata), 16), 0x1000, 0x200, 0x200, 0)
    buf[0x200:0x200 + len(idata)] = idata
    return bytes(buf)


def make_stub_mz(sig: bytes) -> bytes:
    buf = bytearray(0x80)
    buf[0:2] = b'MZ'
    struct.pack_into('<I', buf, 0x3c, 0x40)
    buf[0x40:0x40 + len(sig)] = sig
    return bytes(buf)


def cpio_entry(ino: int, mode: int, name: str, data: bytes, nlink: int = 1) -> bytes:
    name_b = name.encode('utf-8') + b'\x00'
    hdr = (
        f'070701{ino:08x}{mode:08x}{0:08x}{0:08x}{nlink:08x}{0:08x}'
        f'{len(data):08x}{0:08x}{0:08x}{0:08x}{0:08x}{len(name_b):08x}{0:08x}'
    ).encode('ascii')
    out = bytearray(hdr)
    out.extend(name_b)
    while len(out) % 4:
        out.append(0)
    out.extend(data)
    while len(out) % 4:
        out.append(0)
    return bytes(out)


def make_tiny_linux_iso(path: Path) -> None:
    cpio = bytearray()
    cpio.extend(cpio_entry(1, stat.S_IFDIR | 0o755, '.', b''))
    cpio.extend(cpio_entry(2, stat.S_IFREG | 0o755, 'lib/ld-linux.so.2', make_elf32(3)))
    cpio.extend(cpio_entry(3, stat.S_IFREG | 0o755, 'lib/libc-2.0.so', make_elf32(3)))
    cpio.extend(cpio_entry(4, stat.S_IFLNK | 0o777, 'lib/libc.so.6', b'libc-2.0.so'))
    cpio.extend(cpio_entry(5, stat.S_IFREG | 0o755, 'bin/busybox', make_elf32(2, b'/lib/ld-linux.so.2')))
    cpio.extend(cpio_entry(6, stat.S_IFLNK | 0o777, 'bin/sh', b'busybox'))
    cpio.extend(cpio_entry(7, stat.S_IFREG | 0o644, 'etc/passwd', b'root:x:0:0::/root:/bin/sh\n'))
    cpio.extend(cpio_entry(8, stat.S_IFREG | 0o644, 'lib/modules/dummy.ko', b'MODULE'))
    cpio.extend(cpio_entry(9, stat.S_IFCHR | 0o666, 'dev/null', b''))
    cpio.extend(cpio_entry(10, stat.S_IFREG | 0o644, '../evil', b'NO'))
    cpio.extend(cpio_entry(0, 0, 'TRAILER!!!', b''))
    core_gz = gzip.compress(bytes(cpio))

    # Build a minimal ISO 9660 with root -> /boot/{vmlinuz, core.gz}
    def iso_rec(name: bytes, lba: int, size: int, is_dir: bool) -> bytes:
        nlen = len(name)
        pad = 1 if nlen % 2 == 0 else 0
        reclen = 33 + nlen + pad
        rec = bytearray(reclen)
        rec[0] = reclen
        struct.pack_into('<I', rec, 2, lba)
        struct.pack_into('>I', rec, 6, lba)
        struct.pack_into('<I', rec, 10, size)
        struct.pack_into('>I', rec, 14, size)
        rec[25] = 2 if is_dir else 0
        struct.pack_into('<H', rec, 28, 1)
        struct.pack_into('>H', rec, 30, 1)
        rec[32] = nlen
        rec[33:33 + nlen] = name
        return bytes(rec)

    vmlinuz = b'KERNEL'
    boot_lba = 18
    vml_lba = 19
    core_lba = 20
    core_sectors = (len(core_gz) + 2047) // 2048

    root_dir = iso_rec(b'\x00', 17, 2048, True) + iso_rec(b'\x01', 17, 2048, True) + iso_rec(b'BOOT', boot_lba, 2048, True)
    boot_dir = (
        iso_rec(b'\x00', boot_lba, 2048, True)
        + iso_rec(b'\x01', 17, 2048, True)
        + iso_rec(b'VMLINUZ.;1', vml_lba, len(vmlinuz), False)
        + iso_rec(b'CORE.GZ;1', core_lba, len(core_gz), False)
    )
    img = bytearray((core_lba + core_sectors) * 2048)
    pvd_off = 16 * 2048
    img[pvd_off] = 1
    img[pvd_off + 1:pvd_off + 6] = b'CD001'
    img[pvd_off + 6] = 1
    root_ent = iso_rec(b'\x00', 17, 2048, True)
    img[pvd_off + 156:pvd_off + 156 + len(root_ent)] = root_ent
    img[17 * 2048:17 * 2048 + len(root_dir)] = root_dir
    img[boot_lba * 2048:boot_lba * 2048 + len(boot_dir)] = boot_dir
    img[vml_lba * 2048:vml_lba * 2048 + len(vmlinuz)] = vmlinuz
    img[core_lba * 2048:core_lba * 2048 + len(core_gz)] = core_gz
    path.write_bytes(img)


def make_win95_fat16(path: Path) -> None:
    bps = 512
    spc = 1
    rsvd = 1
    nfats = 2
    root_ents = 16  # 1 sector
    spf = 1
    total_sectors = 128
    img = bytearray(total_sectors * bps)
    # Superfloppy FAT16 BPB
    struct.pack_into('<H', img, 11, bps)
    img[13] = spc
    struct.pack_into('<H', img, 14, rsvd)
    img[16] = nfats
    struct.pack_into('<H', img, 17, root_ents)
    struct.pack_into('<H', img, 19, total_sectors)
    struct.pack_into('<H', img, 22, spf)
    fat_off = rsvd * bps
    root_off = fat_off + nfats * spf * bps
    data_off = root_off + 1 * bps

    def set_fat(cl: int, val: int) -> None:
        # Spec-compliant FAT12 (< 4085 clusters) matching FatImageReader.
        for base in (fat_off, fat_off + spf * bps):
            off = base + cl + cl // 2
            cur = struct.unpack_from('<H', img, off)[0]
            if cl & 1:
                cur = (cur & 0x000f) | ((val & 0x0fff) << 4)
            else:
                cur = (cur & 0xf000) | (val & 0x0fff)
            struct.pack_into('<H', img, off, cur)

    set_fat(0, 0xff8)
    set_fat(1, 0xfff)
    next_cl = 2

    def write_file(data: bytes) -> tuple[int, int]:
        nonlocal next_cl
        first = next_cl
        pos = 0
        prev = None
        while pos < len(data) or prev is None:
            cl = next_cl
            next_cl += 1
            chunk = data[pos:pos + bps]
            img[data_off + (cl - 2) * bps:data_off + (cl - 2) * bps + len(chunk)] = chunk
            if prev is not None:
                set_fat(prev, cl)
            prev = cl
            pos += bps
        set_fat(prev, 0xfff)
        return first, len(data)

    def dir_ent(name83: str, attr: int, cl: int, sz: int) -> bytes:
        if '.' in name83:
            s, e = name83.split('.', 1)
        else:
            s, e = name83, ''
        raw = bytearray(32)
        raw[0:8] = s.upper().ljust(8).encode('ascii')
        raw[8:11] = e.upper().ljust(3).encode('ascii')
        raw[11] = attr
        struct.pack_into('<HI', raw, 26, cl, sz)
        return bytes(raw)

    sys_files = [
        ('CRTDLL.DLL', make_pe32_dll(['KERNEL32.DLL'])),
        ('KERNEL32.DLL', make_pe32_dll([])),
        ('COMMDLG.DLL', make_stub_mz(b'NE')),
        ('VMM32.VXD', make_stub_mz(b'LE')),
        ('CP_1252.NLS', b'NLS!'),
    ]
    sys_dir = bytearray()
    for fname, fdata in sys_files:
        cl, sz = write_file(fdata)
        sys_dir.extend(dir_ent(fname, 0x20, cl, sz))
    sys_cl, _ = write_file(bytes(sys_dir))

    font_cl, font_sz = write_file(b'FONT!')
    fonts_dir = dir_ent('TEST.TTF', 0x20, font_cl, font_sz)
    fonts_cl, _ = write_file(fonts_dir)

    win_dir = dir_ent('SYSTEM', 0x10, sys_cl, 0) + dir_ent('FONTS', 0x10, fonts_cl, 0)
    win_cl, _ = write_file(win_dir)
    root_dir = dir_ent('WINDOWS', 0x10, win_cl, 0)
    img[root_off:root_off + len(root_dir)] = root_dir
    path.write_bytes(img)


def main() -> None:
    target = ROOT / 'target'
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='verify-install-env-', dir=target) as td:
        work = Path(td)

        # 1. Tiny Linux ISO synthetic test
        iso = work / 'tiny.iso'
        make_tiny_linux_iso(iso)
        an = run_tool('analyze', str(iso), '--json')
        assert an.returncode == 0, an.stderr
        info = json.loads(an.stdout)
        assert info['kind'] == 'tiny-linux', info
        assert info['skipped'].get('kernel_module') == 1, info
        assert info['skipped'].get('special_node') == 1, info
        assert info['skipped'].get('unsafe_path') == 1, info

        linux_dest = work / 'linux-env'
        inst = run_tool('install', str(iso), '--dest', str(linux_dest), '--symlinks', 'copy')
        assert inst.returncode == 0, inst.stderr
        assert (linux_dest / 'lib' / 'ld-linux.so.2').is_file()
        assert (linux_dest / 'lib' / 'libc.so.6').is_file()  # materialized from symlink
        assert (linux_dest / 'bin' / 'sh').is_file()  # materialized from symlink
        assert not (linux_dest / 'lib' / 'modules').exists()
        assert not (linux_dest / 'dev').exists()
        assert not (work / 'evil').exists()
        assert (linux_dest / 'symlinks.json').is_file()
        for helper in ('env.sh', 'env.ps1', 'env.cmd'):
            text = (linux_dest / helper).read_text(encoding='utf-8')
            assert str(work) not in text, (helper, text)
            assert 'PIL_LINUX_SYSROOT' in text, (helper, text)
        assert run_tool('check', str(linux_dest)).returncode == 0

        # 2. Win95 FAT16 synthetic test
        w95_img = work / 'win95.img'
        make_win95_fat16(w95_img)
        dry = run_tool('install', str(w95_img), '--dest', str(work / 'unused'), '--dry-run')
        assert dry.returncode == 0, dry.stderr
        assert not (work / 'unused').exists()

        w95_dest = work / 'win95-env'
        inst2 = run_tool('install', str(w95_img), '--dest', str(w95_dest))
        assert inst2.returncode == 0, inst2.stderr
        assert (w95_dest / 'dlls' / 'crtdll.dll').is_file()
        assert not (w95_dest / 'dlls' / 'kernel32.dll').exists()
        assert not (w95_dest / 'dlls' / 'vmm32.vxd').exists()
        assert not (w95_dest / 'win16').exists()
        assert (w95_dest / 'fonts' / 'test.ttf').is_file()
        assert (w95_dest / 'nls' / 'cp_1252.nls').is_file()
        manifest = json.loads((w95_dest / 'manifest.json').read_text(encoding='utf-8'))
        assert 'kernel32.dll' in manifest['skipped_builtin_core'], manifest
        assert manifest['builtin_imports'].get('kernel32.dll') == 1, manifest
        for helper in ('env.sh', 'env.ps1', 'env.cmd'):
            text = (w95_dest / helper).read_text(encoding='utf-8')
            assert str(work) not in text, (helper, text)
            assert 'PIL_WIN32_DLL_PATH' in text, (helper, text)
        assert run_tool('check', str(w95_dest)).returncode == 0

        # Optional --include-win16 places NE16 DLLs under win16/, never dlls/
        w95_16 = work / 'win95-env-16'
        assert run_tool('install', str(w95_img), '--dest', str(w95_16), '--include-win16').returncode == 0
        assert (w95_16 / 'win16' / 'commdlg.dll').is_file()
        assert not (w95_16 / 'dlls' / 'commdlg.dll').exists()

        # Tampered file must fail check
        (w95_dest / 'dlls' / 'crtdll.dll').write_bytes(b'TAMPERED')
        assert run_tool('check', str(w95_dest)).returncode != 0

    print('Guest environment installer verification passed.')


if __name__ == '__main__':
    main()
