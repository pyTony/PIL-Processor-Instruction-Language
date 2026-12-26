#!/usr/bin/env python3
"""Compile original COM/MZ fixtures and run native applications without inputs.

Checks the native executable's shared-library path and protocol, including zero
interpreter fallback for these fixtures. It does not certify arbitrary binaries.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def build_elf32(code, writable=False, base_vaddr=0x08048000):
    code_offset = 0x100
    file_len = code_offset + len(code)
    entry = base_vaddr + code_offset
    buf = bytearray(file_len)
    buf[0:4] = b'\x7fELF'
    buf[4] = 1  # ELFCLASS32
    buf[5] = 1  # ELFDATA2LSB
    buf[6] = 1  # EV_CURRENT
    struct.pack_into('<HHIIIIIHHH', buf, 16, 2, 3, 1, entry, 52, 0, 0, 52, 32, 1)
    flags = 4 | 1 | (2 if writable else 0)  # PF_R | PF_X [| PF_W]
    struct.pack_into('<IIIIIIII', buf, 52, 1, 0, base_vaddr, base_vaddr, file_len, file_len, flags, 0x1000)
    buf[code_offset:] = code
    return bytes(buf)


def build_pe32(image_base, text, idata=b'', edata=b'', reloc=b'', is_dll=False, writable_text=False):
    buf = bytearray(0x200)
    buf[0:2] = b'MZ'
    struct.pack_into('<I', buf, 0x3c, 0x40)
    buf[0x40:0x44] = b'PE\0\0'
    secs = [(0x1000, text, 0x60000020 | (0x80000000 if writable_text else 0))]
    if idata:
        secs.append((0x2000, idata, 0xc0000040))
    if edata:
        secs.append((0x3000, edata, 0x40000040))
    if reloc:
        secs.append((0x4000, reloc, 0x42000040))
    chars = 0x0102 | (0x2000 if is_dll else 0)
    struct.pack_into('<HHIIIHH', buf, 0x44, 0x014c, len(secs), 0, 0, 0, 224, chars)
    opt = 0x58
    struct.pack_into('<H', buf, opt, 0x010b)
    struct.pack_into('<I', buf, opt + 16, 0x1000)
    struct.pack_into('<I', buf, opt + 28, image_base)
    struct.pack_into('<I', buf, opt + 32, 0x1000)
    struct.pack_into('<I', buf, opt + 36, 0x200)
    struct.pack_into('<I', buf, opt + 56, 0x5000)
    struct.pack_into('<I', buf, opt + 60, 0x200)
    struct.pack_into('<I', buf, opt + 92, 16)
    if edata:
        struct.pack_into('<II', buf, opt + 96 + 0, 0x3000, len(edata))
    if idata:
        struct.pack_into('<II', buf, opt + 96 + 8, 0x2000, len(idata))
    if reloc:
        struct.pack_into('<II', buf, opt + 96 + 40, 0x4000, len(reloc))
    file_off = 0x200
    for i, (rva, data, sflags) in enumerate(secs):
        sh = opt + 224 + i * 40
        struct.pack_into('<IIIII', buf, sh + 8, max(len(data), 1), rva, len(data), file_off, 0)
        struct.pack_into('<I', buf, sh + 36, sflags)
        buf.extend(data)
        file_off += len(data)
    return bytes(buf)


def build_pe_imports(dlls, idata_rva=0x2000):
    desc_bytes = (len(dlls) + 1) * 20
    out = bytearray(desc_bytes)
    ptrs_off = desc_bytes
    iat_offsets = []
    for _, funcs in dlls:
        iat_offsets.append(ptrs_off)
        ptrs_off += (len(funcs) + 1) * 4
    out.extend(b'\x00' * (ptrs_off - desc_bytes))
    slots = []
    for di, (dll_name, funcs) in enumerate(dlls):
        name_rva = idata_rva + len(out)
        out.extend(dll_name.encode('ascii') + b'\x00')
        iat_off = iat_offsets[di]
        struct.pack_into('<II', out, di * 20 + 12, name_rva, idata_rva + iat_off)
        fslots = []
        for fi, fname in enumerate(funcs):
            hn_rva = idata_rva + len(out)
            out.extend(b'\x00\x00' + fname.encode('ascii') + b'\x00')
            slot_off = iat_off + fi * 4
            struct.pack_into('<I', out, slot_off, hn_rva)
            fslots.append(idata_rva + slot_off)
        slots.append(fslots)
    return bytes(out), slots


def build_pe_exports(dll_name, exports, edata_rva=0x3000):
    out = bytearray(40)
    funcs_off = len(out)
    out.extend(b'\x00' * (len(exports) * 4))
    names_off = len(out)
    out.extend(b'\x00' * (len(exports) * 4))
    ords_off = len(out)
    out.extend(b'\x00' * (len(exports) * 2))
    dll_name_rva = edata_rva + len(out)
    out.extend(dll_name.encode('ascii') + b'\x00')
    for i, (name, rva) in enumerate(exports):
        name_rva = edata_rva + len(out)
        out.extend(name.encode('ascii') + b'\x00')
        struct.pack_into('<I', out, funcs_off + i * 4, rva)
        struct.pack_into('<I', out, names_off + i * 4, name_rva)
        struct.pack_into('<H', out, ords_off + i * 2, i)
    struct.pack_into('<IIIIIII', out, 12, dll_name_rva, 1, len(exports), len(exports),
                     edata_rva + funcs_off, edata_rva + names_off, edata_rva + ords_off)
    return bytes(out)


def build_pe_reloc_highlow(page_rva, offsets):
    size = 8 + len(offsets) * 2
    if size % 4 != 0:
        size += 2
    out = bytearray(size)
    struct.pack_into('<II', out, 0, page_rva, size)
    for i, off in enumerate(offsets):
        struct.pack_into('<H', out, 8 + i * 2, (3 << 12) | off)
    return bytes(out)


def check(engine, runtime, work, name, data, tail, expected, exit_code, pil=False, expect_zero_interp=True, force=False, guest_format=None, extra_env=None):
    source = work / name
    source.write_bytes(data)
    output = work / ('output-pil' if pil else 'output')
    cmd = [sys.executable, str(ROOT / 'tools' / 'compile_application.py'),
           str(source), '--engine', str(engine), '--runtime', str(runtime),
           '--output-dir', str(output)]
    if pil:
        cmd.append('--pil')
    if force:
        cmd.append('--force')
    subprocess.run(cmd, cwd=ROOT, check=True)
    suffix = '.exe' if os.name == 'nt' else ''
    executable = output / ('Native_' + source.stem + suffix)
    metadata = json.loads(executable.with_suffix('.native.json').read_text())
    assert metadata['original_file_required_at_runtime'] is False
    assert metadata['retained_executable_resources'] is True
    if guest_format is not None:
        assert metadata['guest_format'] == guest_format, metadata
    if pil or guest_format in ('linux-elf32', 'win32-pe32'):
        identity = hashlib.sha256(data).hexdigest()[:16]
        target_dir = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')).resolve()
        emitted = (target_dir / 'native-applications' / f'{source.stem}-{identity}' / 'application.rs').read_text(encoding='utf-8')
        assert 'pil_run_application_v1' in emitted
        assert 'dine_run_pil_v1' not in emitted
        assert 'DINE_PROTOCOL' not in emitted
    source.unlink()
    assert not source.exists()
    config = work / 'empty.conf'
    config.write_text('', encoding='utf-8')
    env = {**os.environ, 'DINE_TEXT': 'headless', 'DINE_PROTOCOL': '0', 'PILDOS_CONFIG': str(config)}
    if extra_env:
        env.update(extra_env)
    result = subprocess.run([str(executable), *tail], cwd=work, env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30)
    assert result.returncode == exit_code, (result.returncode, result.stderr)
    assert result.stdout.replace(b'\r\n', b'\n') == expected.encode(), result.stdout
    process = subprocess.Popen([str(executable), *tail], cwd=work,
                               env={**env,'DINE_PROTOCOL':'1'}, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, text=True, encoding='utf-8')
    try:
        initial = json.loads(process.stdout.readline())
        assert initial['steps'] == 0
        process.stdin.write('run 10000\n')
        process.stdin.flush()
        reply = json.loads(process.stdout.readline())
        assert reply['ok'] and reply['status'] == 'exit', reply
        assert reply['detail'] == f'exit code {exit_code}', reply
        if expect_zero_interp:
            assert reply['interpreter_instructions'] == 0, reply
        assert 0 < reply['native_total_instructions'] <= reply['steps'], reply
        if pil or guest_format in ('linux-elf32', 'win32-pe32'):
            # native_total also counts the shared block engine; this counts generated code only.
            assert 0 < reply['pil_compiled_instructions'] <= reply['steps'], reply
        process.stdin.write('quit\n')
        process.stdin.flush()
        json.loads(process.stdout.readline())
        process.wait(timeout=10)
        assert process.returncode == 0
        print(f'{name}: native executable + shared library, no external input, '
              f"{reply['native_total_instructions']} native PIL retirements, {reply['interpreter_instructions']} interpreted")
    finally:
        if process.poll() is None:
            process.kill()
            process.wait()
        for stream in (process.stdin, process.stdout, process.stderr):
            stream.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--engine', type=Path, required=True)
    parser.add_argument('--runtime', type=Path, required=True)
    args = parser.parse_args()
    target = ROOT / 'target'
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='native-proof-', dir=target) as directory:
        work = Path(directory)
        check(args.engine.resolve(), args.runtime.resolve(), work, 'PROOFC.COM',
              bytes.fromhex('ba0c01b409cd21b82a4ccd21') + b'Native proof\r\n$',
              [], 'Native proof\n', 42)
        check(args.engine.resolve(), args.runtime.resolve(), work, 'PROOFM.EXE',
              (ROOT / 'programs' / 'dos' / 'MZARGS.EXE').read_bytes(),
              ['A', 'B'], 'PIL MZ:  A B\n', 0)
        check(args.engine.resolve(), args.runtime.resolve(), work, 'PROOFC.COM',
              bytes.fromhex('ba0c01b409cd21b82a4ccd21') + b'Native proof\r\n$',
              [], 'Native proof\n', 42, pil=True)
        check(args.engine.resolve(), args.runtime.resolve(), work, 'PROOFM.EXE',
              (ROOT / 'programs' / 'dos' / 'MZARGS.EXE').read_bytes(),
              ['A', 'B'], 'PIL MZ:  A B\n', 0, pil=True)
        # Self-modifying code: patches INC AX (0x40) at 0x0109 to INC CX (0x41), exits with CL=1.
        check(args.engine.resolve(), args.runtime.resolve(), work, 'PROOFSMC.COM',
              bytes.fromhex('b90000b041a209019040b44c88c8cd21'),
              [], '', 1, pil=True)

        # Static i386 Linux ELF32: write(1, "ELF:", 4); write(1, argv[1], 2); exit_group(42).
        base = 0x08048000
        code = bytearray()
        code += bytes.fromhex('b804000000bb01000000b9') + (0).to_bytes(4, 'little') + bytes.fromhex('ba04000000cd80')
        code += bytes.fromhex('8b4c2408b804000000bb01000000ba02000000cd80')
        code += bytes.fromhex('b8fc000000bb2a000000cd80')
        msg_vaddr = base + 0x100 + len(code)
        code[11:15] = msg_vaddr.to_bytes(4, 'little')
        code += b'ELF:'
        elf_bytes = build_elf32(code, writable=False, base_vaddr=base)
        check(args.engine.resolve(), args.runtime.resolve(), work, 'proof_elf',
              elf_bytes, ['OK'], 'ELF:OK', 42, pil=False, guest_format='linux-elf32')
        check(args.engine.resolve(), args.runtime.resolve(), work, 'proof_elf',
              elf_bytes, ['OK'], 'ELF:OK', 42, pil=True, force=True, guest_format='linux-elf32')

        # Self-modifying static i386 Linux ELF32: patches immediate of `mov ebx, 0` at +1 to 7, exits 7.
        smc_code = bytearray()
        patch_addr = base + 0x100 + 8  # operand of `mov ebx, 0` below
        # mov byte [patch_addr], 7; mov ebx, 0; mov eax, 252; int 0x80
        smc_code += b'\xc6\x05' + patch_addr.to_bytes(4, 'little') + b'\x07'
        smc_code += b'\xbb\x00\x00\x00\x00'
        smc_code += b'\xb8\xfc\x00\x00\x00'
        smc_code += b'\xcd\x80'
        check(args.engine.resolve(), args.runtime.resolve(), work, 'proof_elf_smc',
              build_elf32(smc_code, writable=True, base_vaddr=base),
              [], '', 7, pil=True, expect_zero_interp=False, guest_format='linux-elf32')

        # Win32 PE32 calling Rust builtin kernel32!GetStdHandle, WriteFile, ExitProcess.
        pe_base = 0x00400000
        idata, slots = build_pe_imports([('KERNEL32.DLL', ['GetStdHandle', 'WriteFile', 'ExitProcess'])])
        iat_std, iat_write, iat_exit = (pe_base + slots[0][0], pe_base + slots[0][1], pe_base + slots[0][2])
        pe_code = bytearray()
        pe_code += b'\x6a\xf5\xff\x15' + iat_std.to_bytes(4, 'little')
        pe_code += b'\x6a\x00\x6a\x00\x6a\x06\x68'
        pe_msg_patch = len(pe_code)
        pe_code += b'\x00\x00\x00\x00\x50\xff\x15' + iat_write.to_bytes(4, 'little')
        pe_code += b'\x6a\x2a\xff\x15' + iat_exit.to_bytes(4, 'little')
        pe_msg_va = pe_base + 0x1000 + len(pe_code)
        pe_code[pe_msg_patch:pe_msg_patch + 4] = pe_msg_va.to_bytes(4, 'little')
        pe_code += b'WIN32!'
        check(args.engine.resolve(), args.runtime.resolve(), work, 'proof_win32.exe',
              build_pe32(pe_base, bytes(pe_code), idata=idata),
              [], 'WIN32!', 42, guest_format='win32-pe32')

        # Win32 PE32 hybrid: exe compiled without DLL; guest DLL loaded & relocated at runtime.
        dll_dir = work / 'win32_dlls'
        dll_dir.mkdir()
        dll_pref = 0x00500000
        d_idata, d_slots = build_pe_imports([('KERNEL32.DLL', ['GetStdHandle', 'WriteFile'])])
        d_std, d_write = dll_pref + d_slots[0][0], dll_pref + d_slots[0][1]
        d_code = bytearray(b'\xb8\x01\x00\x00\x00\xc2\x0c\x00')  # DllMain -> return 1
        d_export_off = len(d_code)
        relocs = []
        d_code += b'\x6a\xf5\xff\x15'
        relocs.append(len(d_code))
        d_code += d_std.to_bytes(4, 'little')
        d_code += b'\x6a\x00\x6a\x00\x6a\x07\x68'
        d_msg_patch = len(d_code)
        relocs.append(d_msg_patch)
        d_code += b'\x00\x00\x00\x00\x50\xff\x15'
        relocs.append(len(d_code))
        d_code += d_write.to_bytes(4, 'little')
        d_code += b'\x8b\x44\x24\x04\x03\x44\x24\x08\xc2\x08\x00'
        d_msg_va = dll_pref + 0x1000 + len(d_code)
        d_code[d_msg_patch:d_msg_patch + 4] = d_msg_va.to_bytes(4, 'little')
        d_code += b'HYBRID!'
        d_edata = build_pe_exports('guest_math.dll', [('add_msg', 0x1000 + d_export_off)])
        d_reloc = build_pe_reloc_highlow(0x1000, relocs)
        (dll_dir / 'guest_math.dll').write_bytes(
            build_pe32(dll_pref, bytes(d_code), idata=d_idata, edata=d_edata, reloc=d_reloc, is_dll=True)
        )
        h_idata, h_slots = build_pe_imports([
            ('guest_math.dll', ['add_msg']),
            ('KERNEL32.DLL', ['ExitProcess']),
        ])
        h_code = bytearray()
        h_code += b'\x6a\x13\x6a\x17\xff\x15' + (pe_base + h_slots[0][0]).to_bytes(4, 'little')
        h_code += b'\x50\xff\x15' + (pe_base + h_slots[1][0]).to_bytes(4, 'little')
        # Guest DLL code runs via the shared interpreter; exe code runs in compiled PIL blocks.
        check(args.engine.resolve(), args.runtime.resolve(), work, 'proof_win32_hybrid.exe',
              build_pe32(pe_base, bytes(h_code), idata=h_idata),
              [], 'HYBRID!', 42, expect_zero_interp=False, guest_format='win32-pe32',
              extra_env={'PIL_WIN32_DLL_PATH': str(dll_dir)})
    print('Native application integration checks passed.')


if __name__ == '__main__':
    main()
