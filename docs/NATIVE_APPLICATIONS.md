# Prepared native applications

The application compiler prepares native CPU calls and completes initial DOS
relocation ahead of time. Its output imports the shared Dine library. The
compiler and library are the same for every program; generated applications
contain no CPU, flag, DOS, BIOS or device implementation.

```powershell
python tools/compile_application.py path/to/application.exe
```

The default output is `programs/compiled/Native_application.exe` on Windows
(no `.exe` suffix on Unix), plus the shared Dine library and a `.native.json`
description. Keep the library beside the native executable. Multiple native
applications in the same output folder use that one library. Rust and Cargo
are needed to build; the original DOS executable is not an external dependency
when running the result.

## Where the program finds its files

A native application (and a `Dine_<program>` launcher) sees its files as it
would when DOS runs it from its own folder:

- The folder you start it from is the current drive and directory. If a
  configured host drive (such as `D=driveD`) contains that folder, the
  program starts there, cd'ed into it; otherwise the folder goes on a free
  letter (E: down to A:) and every configured drive stays.
- The program's own path in its environment, which DOS 3+ programs read to
  find support files beside themselves, names **the native executable's
  folder**: through a configured drive that contains it (for example
  `D:\TP\BIN\TURBO.EXE`), else that folder on a free letter (E: down to A:).

So keep a native application in the same folder as the support files its
original expects beside itself. For Turbo Pascal, compile into the folder
that holds TURBO.TPL, TURBO.TPH and TPC.CFG:

```powershell
python tools/compile_application.py driveD/TP/BIN/TPC.EXE --output-dir driveD/TP/BIN
```

`Native_TPC.exe` then finds TURBO.TPL from any working folder, and the files
you name on its command line are taken from the folder you start it in.

Native applications use the shared DOS configuration: `PILDOS_CONFIG` takes
precedence, followed by `pildos.conf` in the launch directory. If neither is
present there, the native launcher searches its executable's parent folders
for `pildos.conf`, so an application in a nested output directory can still
find the checkout configuration. On Windows the native application uses the
DOS window frontend; `mouse=true` enables the guest mouse driver and host
pointer input. Keep the application's `dine.dll` beside it when rebuilding the
shared runtime.

For a local compiler/runtime build, pass `--engine` and `--runtime`. Use
`--output-dir` for a separate destination. The helper refuses existing native
application outputs and a destination containing a different shared runtime.
Compiler intermediates live under `target/native-applications/` and are not
runtime dependencies. Paths in generated Rust are relative to those files.

## What executes

The compiler enumerates every possible byte entry in the relocated initial
image and the executable resource, including unvisited functions and indirect
targets. Available native forms become calls with constant arguments and saved
bindings/address metadata. A compact native jump table selects those calls.
There is no runtime x86 decoding or PIL-token interpretation on that path.
Control flow, CPU effects and instruction retirement use shared native forms;
DOS/BIOS, devices, interrupts and presentation remain shared Dine services.

The prepared startup has zero relocation entries. The usual shared DOS
initialization still creates the PSP, environment, memory arena, devices and
configured drives for the current launch. Initial CS:IP and SS:SP and the
already relocated memory image come from compilation.

The complete original input is retained **as a read-only executable resource**
for DOS self-reads and overlays; relocated initial memory is retained as data
and for execution guards. This is not a package without original instruction
bytes. Keeping these bytes preserves file-read behavior and permits the user-
authorized reference path for changed code. Runtime execution does not require
the original input file on disk.

When DOS reads an executable resource into RAM, shared memory origin hints let
unchanged loaded instructions use their ahead-of-time calls at the new address.
Hints do not authorize execution: the bytes and current execution context must
still match. Changed instructions, generated code, unavailable native forms and
unsupported compilation contexts use the shared interpreter separately. No
observed trace is treated as a complete inventory of the original program.

This version prepares 16-bit-default real-mode code with 16-bit stacks. Other
execution contexts retain the reference path. It does not replace Pascal's
DOS-target compiler with a host-target Pascal compiler: generated DOS programs
can themselves be passed to `compile_application.py`.

## Diagnostics

`DINE_PROTOCOL=1` selects Dine's existing JSON session protocol for diagnostics
without consuming an original application's command-line option. Snapshots
report native and interpreted retirements separately. Successfully compiling
an application does not assert complete native coverage or prove equivalence
of every function of an arbitrary closed binary.
