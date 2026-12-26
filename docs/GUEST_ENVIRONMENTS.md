# Target-side guest environments (`tools/install_env.py`)

When running guest binaries directly on PIL's shared runtime (`pil --run-elf`,
`pil --run-pe`, or compiled `Native_<app>` executables using
`pil_run_application_v1`), you do **not** need an entire bootable guest OS on
the target machine. Only the reusable user-mode files belong on the target side;
kernel-, hardware-, and VxD-coupled pieces stay out because PIL/Dine provides
the CPU, paging, syscalls, and core system DLLs in portable Rust.

## What to extract vs. skip

| Guest OS | Extract to target side | Intentionally skipped (and why) |
|---|---|---|
| **Tiny Linux** (ISO / `core.gz` / rootfs dir) | Dynamic linker (`lib/ld-linux*.so*`), shared libraries (`lib/*.so*`, `usr/lib/*.so*`, `usr/lib/gconv/*`), userland (`bin/*`, `usr/bin/*`, non-udev `sbin/*`), runtime config (`etc/*`), optional `usr/share/*` (`--profile full`). Symlinks are recorded in `symlinks.json` and copied by default so the folder works on Windows, Linux, macOS, and Termux. | Kernel images (`boot/*`, `vmlinuz`), kernel modules (`lib/modules/*`, `*.ko*`), device nodes (`dev/*`), virtual mountpoints (`proc/`, `sys/`, `run/`, `mnt/`). PIL handles `int 0x80` syscalls and virtual `/dev/null` directly in Rust. |
| **Windows 95** (installed FAT `.img` / extracted dir / ISO) | Upper-layer 32-bit i386 PE32 DLLs (`dlls/*.dll`, lowercase for case-sensitive hosts) such as C runtimes (`crtdll.dll`, `msvcrt*.dll`), common controls/dialogs (`comctl32.dll`, `comdlg32.dll`), compression/version/OLE helpers, plus fonts (`fonts/*.ttf`, `*.fon`) and NLS tables (`nls/*.nls`). Optional 16-bit NE libraries go into `win16/` only when `--include-win16` is passed. | `LE`/`LX` VxD drivers (`*.vxd`, `*.386`), non-DLL executables, 16-bit `NE` binaries (unless `--include-win16`), and core Win95 system DLLs shadowed by PIL/Dine's Rust builtins (`kernel32.dll`, `user32.dll`, `gdi32.dll`, `advapi32.dll`, `winmm.dll`, `ddraw.dll`, `dsound.dll`, `wsock32.dll`, `ws2_32.dll`, `shell32.dll`, `mpr.dll`, `winspool.drv`, etc.). |

## Commands

`tools/install_env.py` uses Python 3.10+ standard library only for ISO 9660
(+ Rock Ridge), gzip/CPIO (`newc`/`crc`), FAT12/FAT16/FAT32 (+ VFAT LFN), and
directory sources. Extracting directly from multi-cabinet Win95 installation
ISOs uses `cabextract`, `7z`, or Windows' built-in `expand` if available.

```sh
# 1. Inspect a source without writing any files
python tools/install_env.py analyze path/to/TinyCore-current.iso
python tools/install_env.py analyze path/to/win95.img

# 2. Install portable target-side environments
python tools/install_env.py install path/to/TinyCore-current.iso --dest envs/tiny-linux --profile standard --symlinks copy
python tools/install_env.py install path/to/win95.img --dest envs/win95 --profile standard

# 3. Verify integrity (SHA-256 hashes, no builtin-shadowing DLLs)
python tools/install_env.py check envs/tiny-linux
python tools/install_env.py check envs/win95
```

## Activating an installed environment

Every installed folder contains three portable activation scripts (`env.sh`,
`env.ps1`, `env.cmd`) that resolve their own directory at runtime with zero
hardcoded host paths:

- **Tiny Linux (`PIL_LINUX_SYSROOT`):**
  ```sh
  . envs/tiny-linux/env.sh
  pil --run-elf path/to/i386_binary
  ```
  Absolute paths opened by the guest (for example `/etc/passwd`) resolve inside
  `PIL_LINUX_SYSROOT` with `..` clamped so guests cannot escape the sysroot.
  `/dev/null` is handled natively in Rust.

- **Windows 95 (`PIL_WIN32_DLL_PATH`):**
  ```powershell
  . envs\win95\env.ps1
  pil --run-pe path\to\win32_app.exe
  ```
  Non-builtin guest DLL imports resolve from the executable folder,
  `PIL_WIN32_DLL_PATH`, or the current working directory.

Keep all extracted third-party environments out of Git (for example under
`envs/` or `target/`).

See [Cross-OS native targets plan](development/CROSS_OS_NATIVE_TARGETS_PLAN.md)
for the roadmap covering dynamic Linux ELF32, Win32 hybrid expansion, Win16
(`NE`), PC-to-Termux cross-installation, and standalone Android APKs.
