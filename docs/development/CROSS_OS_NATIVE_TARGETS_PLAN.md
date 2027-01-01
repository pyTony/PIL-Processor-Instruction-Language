# Cross-OS native targets plan

This document records the incremental plan for running and ahead-of-time
compiling guest programs from multiple operating systems onto any host target
(Windows, Linux, macOS, Termux, and standalone Android) through one
OS-agnostic library boundary.

## Foundation already in place

- **OS-agnostic application wrapper (`PILIMG02` / `pil_run_application_v1`):**
  `pil --emit-native-pil` and `tools/compile_application.py` emit CPU-only
  PIL-lowered Rust basic blocks plus raw `argc`/`argv` handoff into the shared
  `dine` library. Generated applications contain no DOS, Linux, Windows, or
  protocol logic.
- **Guest OS personalities inside the shared library:**
  - **16-bit real-mode DOS** (`.COM` and MZ `.EXE`)
  - **Static i386 Linux ELF32** (`src/linux_elf.rs`, `pil --run-elf`,
    `PIL_LINUX_SYSROOT`, virtual `/dev/null`)
  - **Win32 PE32 with hybrid guest DLL loading** (`src/win32_pe.rs`,
    `pil --run-pe`, `PIL_WIN32_DLL_PATH`): core DLLs (`kernel32.dll`,
    `user32.dll`, `advapi32.dll`) dispatch to portable Rust handlers while
    upper-layer/app DLLs load, relocate, and execute as guest x86 code.
- **Portable environment installer (`tools/install_env.py`):**
  Pure Python 3.10+ stdlib utility (`analyze`, `install`, `check`) that
  extracts only reusable user-mode files from Tiny Linux media (ISO 9660 + Rock
  Ridge, gzip/CPIO) and Win95 media (installed FAT12/16/32 `.img`, extracted
  dir, or ISO with optional CAB bridge) and generates self-locating `env.sh`,
  `env.ps1`, and `env.cmd` scripts with zero hardcoded host paths.

## Booted VM installs vs. user-mode target environments

- **OS installers** (Win95 setup, Tiny Core `tc-install`) probe hardware,
  partition disks, write boot sectors, and require kernel/VxD privileges. They
  belong in PIL's booted PC VM (`pil --dos-console --boot ...`; see
  [BOOT.md](../BOOT.md)).
- **User-mode target environments** skip kernels, kernel modules, device nodes,
  VxDs, and builtin-shadowed core DLLs. A tricky app or OS installer can be run
  once in a booted VM onto a FAT `.img`, then extracted with
  `tools/install_env.py` for portable execution on any host target.

## Persistent hybrid OS execution

Direct user-mode personalities are not equivalent to a booted guest OS. The
[hybrid OS and storage plan](HYBRID_OS_PLAN.md) defines the separate path for
native blocks executing within a persistent guest machine, with the original
OS owning address spaces, scheduling, system calls and filesystem coherence.

## Measured Win95 builtin API priority

Across the 274 upper-layer files extracted from a local Win95 FAT16 image
(`dlls/`, `fonts/`, `nls/`), the most frequently imported builtin DLLs are:

| Builtin DLL | Importing guest DLLs |
|---|---|
| `kernel32.dll` | 217 |
| `user32.dll` | 162 |
| `advapi32.dll` | 114 |
| `gdi32.dll` | 93 |
| `shell32.dll` | 37 |
| `mpr.dll` | 22 |
| `winmm.dll` | 20 |
| `ddraw.dll` | 12 |
| `wsock32.dll` | 9 |
| `dciman32.dll` | 3 |

## Implementation checks

Use the [console filters](../../programs/win95/filters/README.md) to compare
direct PE32 execution and compiled output with the same input and arguments.
For Linux, distinguish a missing dynamic loader from an absent sysroot file.
Installing files alone does not implement `PT_INTERP`.

## Step-by-step roadmap

### Step 1: Dynamic i386 Linux ELF32 (`PT_INTERP` / `ld-linux.so.2`)

- Support loading `PT_INTERP` dynamic linker from `PIL_LINUX_SYSROOT`
  alongside `ET_DYN` (PIE / shared object) mappings and `AT_BASE`.
- Add file-backed `mmap`/`mmap2` and optional `symlinks.json` lookup inside
  `PIL_LINUX_SYSROOT` so Tiny Linux userland (`busybox`, `libc.so.6`, and
  unpacked `.tcz` extensions) run cleanly even on hosts without POSIX symlinks.

### Step 2: Win32 PE32 hybrid expansion

- Expand `kernel32.dll` and `advapi32.dll` coverage driven by real Win95
  console apps and original `crtdll.dll` / `msvcrt*.dll` guest DLLs.
- Add a lightweight virtual Registry backed by a portable file inside the
  installed environment directory (no host Windows Registry dependency).
- Add `CreateProcessA`, GDI/User32 windowing, WinMM audio, and DirectDraw
  surfaces mapped onto Dine's existing portable framebuffer, input, and audio
  frontends (Win32 window on Windows, X11 on Linux/Termux:X11).
- Support `shell32.dll`, `mpr.dll`, `wsock32.dll`, and `dciman32.dll` builtins
  as real apps request them.

### Step 3: PC → Termux cross-installer and bundle builder

- Add a bundle command that packages an app, its portable guest environment
  (`--symlinks copy`), and a self-locating `run.sh` into a `.tar.gz`.
- Support two build modes for ARM64 Termux:
  1. **Compile on Termux:** ship OS-agnostic `application.rs` + `.pilimg` and
     compile locally against Termux's `libdine.so` (or run via `pil --run-pe`
     / `--run-elf`).
  2. **Cross-compile on PC:** target `aarch64-linux-android` with the Android
     NDK clang linker to emit `libdine.so` (`--features dine-library,x11`) and
     `Native_<app>` on the PC so the phone needs no Rust toolchain.

## Deferred proposals

The [archived native targets](../history/plans/DEFERRED_NATIVE_TARGETS.md)
preserve Win16, standalone APK and additional ISA proposals. The existing
[Z80 and CP/M implementation](../Z80_CPM.md) runs separately from
`pil_run_application_v1`.

## Related documents

- [Prepared native applications](../NATIVE_APPLICATIONS.md)
- [Target-side guest environments](../GUEST_ENVIRONMENTS.md)
- [Booted PC validation](PC_VALIDATION.md)
- [Booting disk images](../BOOT.md)
