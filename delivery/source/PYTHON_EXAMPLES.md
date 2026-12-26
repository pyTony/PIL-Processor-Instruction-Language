# Python examples

These examples use the optional Python 3.10+ tools documented in [Python extras](PYTHON_EXTRAS.md). For examples that require no Python, see [Runnable examples](EXAMPLES.md).

All commands run from the root of a built PIL checkout. Replace `target/release/pil` with `.\target\release\pil.exe` on Windows PowerShell.

## 1. Create, run, and natively compile a minimal DOS `.COM`

This original 12-byte program prints `OK` and exits with status `42`:

```sh
python -c "from pathlib import Path; Path('hello.com').write_bytes(bytes.fromhex('ba0c01b409cd21b82a4ccd21') + b'OK\r\n$')"
```

Run it, then compile it to an OS-agnostic native executable:

```sh
./target/release/pil --dos-text --plain hello.com
python tools/compile_application.py hello.com --pil --output-dir out
./out/Native_hello   # prints "OK" and exits with code 42
```

## 2. Create, run, and natively compile a static i386 Linux ELF32 binary

This original ELF32 binary prints `ELF:OK` (using `write` + `argv[1]`) and exits with code `42` (`exit_group`):

```sh
python -c "
import struct
from pathlib import Path
base, off = 0x08048000, 0x100
code = bytearray(bytes.fromhex('b804000000bb01000000b900000000ba04000000cd808b4c2408b804000000bb01000000ba02000000cd80b8fc000000bb2a000000cd80'))
code[11:15] = (base + off + len(code)).to_bytes(4, 'little')
code += b'ELF:'
buf = bytearray(off + len(code))
buf[0:7] = b'\x7fELF\x01\x01\x01'
struct.pack_into('<HHIIIIIHHH', buf, 16, 2, 3, 1, base + off, 52, 0, 0, 52, 32, 1)
struct.pack_into('<IIIIIIII', buf, 52, 1, 0, base, base, len(buf), len(buf), 5, 0x1000)
buf[off:] = code
Path('hello_elf').write_bytes(buf)
"
./target/release/pil --run-elf hello_elf OK
python tools/compile_application.py hello_elf --output-dir out
./out/Native_hello_elf OK   # prints "ELF:OK" and exits with code 42
```

## 3. Create, run, and natively compile a Win32 PE32 binary

This original i386 PE32 executable calls builtin `kernel32.dll` (`GetStdHandle`, `WriteFile`, `ExitProcess`), prints `WIN32!`, and exits with code `42`:

```sh
python -c "
import struct
from pathlib import Path
base = 0x00400000
funcs = ['GetStdHandle', 'WriteFile', 'ExitProcess']
idata = bytearray(40 + (len(funcs) + 1) * 4)
name_rva = 0x2000 + len(idata)
idata += b'KERNEL32.DLL\x00'
struct.pack_into('<II', idata, 12, name_rva, 0x2000 + 40)
slots = []
for i, fn in enumerate(funcs):
    hn = 0x2000 + len(idata)
    idata += b'\x00\x00' + fn.encode() + b'\x00'
    struct.pack_into('<I', idata, 40 + i * 4, hn)
    slots.append(base + 0x2000 + 40 + i * 4)
code = bytearray(b'\x6a\xf5\xff\x15' + slots[0].to_bytes(4, 'little'))
code += b'\x6a\x00\x6a\x00\x6a\x06\x68\x00\x00\x00\x00\x50\xff\x15' + slots[1].to_bytes(4, 'little')
code += b'\x6a\x2a\xff\x15' + slots[2].to_bytes(4, 'little')
code[15:19] = (base + 0x1000 + len(code)).to_bytes(4, 'little')
code += b'WIN32!'
buf = bytearray(0x200)
buf[0:2] = b'MZ'; struct.pack_into('<I', buf, 0x3c, 0x40); buf[0x40:0x44] = b'PE\0\0'
struct.pack_into('<HHIIIHH', buf, 0x44, 0x014c, 2, 0, 0, 0, 224, 0x0102)
struct.pack_into('<H', buf, 0x58, 0x010b)
struct.pack_into('<I', buf, 0x58 + 16, 0x1000)
struct.pack_into('<I', buf, 0x58 + 28, base)
struct.pack_into('<I', buf, 0x58 + 32, 0x1000)
struct.pack_into('<I', buf, 0x58 + 36, 0x200)
struct.pack_into('<I', buf, 0x58 + 56, 0x3000)
struct.pack_into('<I', buf, 0x58 + 60, 0x200)
struct.pack_into('<I', buf, 0x58 + 92, 16)
struct.pack_into('<II', buf, 0x58 + 96 + 8, 0x2000, len(idata))
struct.pack_into('<IIIII', buf, 0x58 + 224 + 8, len(code), 0x1000, len(code), 0x200, 0)
struct.pack_into('<I', buf, 0x58 + 224 + 36, 0x60000020)
struct.pack_into('<IIIII', buf, 0x58 + 224 + 40 + 8, len(idata), 0x2000, len(idata), 0x200 + len(code), 0)
struct.pack_into('<I', buf, 0x58 + 224 + 40 + 36, 0xc0000040)
buf += code + idata
Path('hello_win32.exe').write_bytes(buf)
"
./target/release/pil --run-pe hello_win32.exe
python tools/compile_application.py hello_win32.exe --output-dir out
./out/Native_hello_win32   # prints "WIN32!" and exits with code 42
```

## 4. Install and activate a portable target-side guest environment

```sh
# Inspect without writing
python tools/install_env.py analyze path/to/tiny-linux.iso
python tools/install_env.py analyze path/to/win95.img

# Extract reusable user-mode files only
python tools/install_env.py install path/to/tiny-linux.iso --dest envs/tiny-linux --symlinks copy
python tools/install_env.py install path/to/win95.img --dest envs/win95

# Verify SHA-256 manifest
python tools/install_env.py check envs/tiny-linux
python tools/install_env.py check envs/win95
```

Activate with `. envs/win95/env.sh` (Unix), `. envs\win95\env.ps1` (PowerShell), or `envs\win95\env.cmd` (`cmd.exe`).

## 5. Step a raw x86 binary created with Python

```sh
python -c "from pathlib import Path; Path('tiny.bin').write_bytes(bytes.fromhex('b041e6e9f4'))"
./target/release/pil --repl --load tiny.bin
```

Inside the debugger, try `step`, `regs`, `run`, `serial tx`, and `quit`.

## 6. Download starter DOS / CP/M software

```sh
python tools/download_software.py --list
python tools/download_software.py freedos edit --unpack
```

See [Python extras](PYTHON_EXTRAS.md) and [Runnable examples (no Python)](EXAMPLES.md).
