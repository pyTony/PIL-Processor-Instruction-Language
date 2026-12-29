# PIL / Dine

| <img src="launcher/icons/PILdos.png" width="72" alt="PIL DOS logo"> | <img src="launcher/icons/PILcpm.png" width="72" alt="PIL CP/M logo"> | <img src="launcher/icons/PILkolibri.png" width="72" alt="PIL KolibriOS logo"> | <img src="launcher/icons/PILlinux.png" width="72" alt="PIL Linux logo"> |
| :---: | :---: | :---: | :---: |
| **PIL DOS** | **PIL CP/M** | **PIL KolibriOS** | **PIL Linux** |

**PIL** (Processor Instruction Language) is a portable Rust CPU engine and runtime described by `.pil` ISA definitions (x86 386–686 and Z80). **Dine** is the shared, program-independent library exposing DOS, Linux ELF32, Win32 PE32, and bootable PC services to the `pil` CLI and ahead-of-time compiled native applications.

This `main` branch contains the clean runtime source, the self-contained [`launcher/`](launcher/README.md) directory, and essential documentation. Full development history, tests, and design plans live on the [`dev` branch](https://github.com/pyTony/PIL-Processor-Instruction-Language/tree/dev).

## PIL Launcher (start here)

The self-contained [`launcher/`](launcher/README.md) directory holds the graphical launcher, prepared icons (`launcher/icons/`), single desktop shortcut maker, integrated starter-software downloader (**Downloads…**), and cross-platform Windows/Linux installer and updater (**Setup / Install…**).

**Windows:**

```powershell
launcher\PILlauncher.cmd
# Optional: create the single "PIL Launcher" desktop shortcut
python launcher/make_launcher_shortcut.py
```

**Linux / macOS:**

```sh
sh launcher/PILlauncher.sh
# Optional: create the single "PIL Launcher" desktop/menu shortcut
python3 launcher/make_launcher_shortcut.py
```

Without Python/Tk, `launcher\PILlauncher.cmd` and `launcher/PILlauncher.sh` fall back to the built-in Rust profile launcher (`pil --launcher`).

## Build

Requires Rust and Cargo (`edition 2021`). Core runtime operation (including `pil` and the `PILdos.vbs` / `PILdos.sh` launchers) requires no Python; optional Python 3.10+ helper tools are documented in [Python extras](docs/PYTHON_EXTRAS.md).

**Windows (PowerShell):**

```powershell
cargo build --release --locked
.\target\release\pil.exe --help
```

**Linux / macOS / Termux:**

```sh
cargo build --release --locked
./target/release/pil --help
```

### Lightweight CLI build

From the repository root, run `cargo light` (also `cargo build-light`) to
build `pil` and `pil-files` in `target/light/` with one build job, the full
instruction table, and no Dine C exports or development harness.

```sh
cargo light
./target/light/pil --help
```

For a smaller build, use `cargo light --features compact-interpreter` or
`cargo light --features common-forms`. For a graphical window on Linux or
Termux:X11, use `cargo light --features x11`.

## Current functionality

| Area | What works |
|---|---|
| **DOS (16-bit real mode)** | Run `.COM` / MZ `.EXE` programs and FreeCOM sessions (`--dos-text`, `--dos-console`, `--pildos`) with mounted drives, mouse, ANSI, PC speaker, and Sound Blaster PCM. |
| **Bootable PC** | Boot floppy, hard disk, or El Torito ISO images (`--boot`, `--boot-hd`, `--cdrom`, `--hd-folder`) with VGA/VBE, IDE/ATAPI, PCI, RTC, and optional RTL8139 networking. |
| **Linux i386 (ELF32)** | Run static `ET_EXEC` / `EM_386` binaries (`--run-elf`) with 2-level paging, `int 0x80` syscalls, `PIL_LINUX_SYSROOT`, and virtual `/dev/null`. |
| **Win32 (PE32)** | Run i386 PE32 binaries (`--run-pe`) with builtin Rust `kernel32`/`user32`/`advapi32` handlers and hybrid guest DLL loading (`PIL_WIN32_DLL_PATH`). |
| **AOT native compiler** | Emit OS-agnostic Rust source (`--emit-native-pil`, `--emit-native-application`) calling `pil_run_application_v1` in the shared `dine` library. |
| **Z80 / CP/M 2.2** | Run Z80/Z180 `.COM` programs and the built-in CCP shell (`cargo run --release -p pil-z80 --example pil_cpm`). |
| **Containers & debugger** | Inspect/extract FAT16 and ZIP files (`pil-files --dos-list`, `pil-files --dos-extract`) and debug binaries interactively (`--repl`, `--debug-service`). |

## Quick start

```powershell
# Built-in guest profile launcher (no Python)
.\target\release\pil.exe --launcher

# Interactive DOS setup screen and launcher
Copy-Item pildos.conf.example pildos.conf
.\target\release\pil.exe --pildos

# Run a static i386 Linux ELF32 binary
.\target\release\pil.exe --run-elf path\to\static_i386_elf arg1

# Run a 32-bit Win32 PE32 binary (with optional guest DLL folder)
$env:PIL_WIN32_DLL_PATH = "path\to\win95_env\dlls"
.\target\release\pil.exe --run-pe path\to\app.exe

# Emit OS-agnostic native Rust source calling the shared dine library
.\target\release\pil.exe --emit-native-pil path\to\program.exe out.rs

# Run the built-in debugger on a raw binary or hex file
.\target\release\pil.exe --repl --load path\to\code.bin
```

## Documentation

- [PIL Launcher guide](launcher/README.md) — graphical launcher, icons, single desktop shortcut, software catalog downloads, and prerequisite/updater installer.
- [Usage reference](docs/USAGE.md) — CLI commands, configuration, environment variables, and helper tools.
- [Python extras](docs/PYTHON_EXTRAS.md) — optional Python tools (native app builder, guest environment installer, software downloader, Tk/web frontends, and shortcut scripts).
- [Runnable examples](docs/EXAMPLES.md) — self-contained examples without Python for DOS, PC boot, ELF32/PE32, containers, CP/M, and the debugger.
- [Credits and provenance](docs/CREDITS.md) — references, licensing status, and `DELIVERY.json` / `SHA256SUMS` metadata.
