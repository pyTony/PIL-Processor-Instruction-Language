# Usage reference

Use `pil --help` for the complete flag summary. Replace `pil` with `.\target\release\pil.exe` on Windows or `./target/release/pil` on Linux/macOS/Termux.

## 1. DOS sessions & configuration

Copy `pildos.conf.example` to `pildos.conf` and edit drive paths to point at your own local disk images or folders.

| Command | Purpose |
|---|---|
| `pil --pildos [CONFIG]` | Open the Rust setup screen and launch the configured program. |
| `pil --dos-text [OPTIONS] [PROGRAM]` | Run DOS in the current terminal (`--plain` forces UTF-8 transcript mode). |
| `pil --dos-console [--window\|--tty] [OPTIONS] [PROGRAM]` | Run DOS with keyboard/screen (`--window`: Win32 on Windows, X11 on Linux/Termux with `--features x11`). |
| `pil --dos-probe [--steps N] PROGRAM...` | Run bounded diagnostic probes on DOS `.COM`/`.EXE`/`.img`/`.zip` inputs. |

Useful DOS options: `--config FILE`, `--mount DIR`, `--args TEXT`, `--ansi`, `--mouse`, `--fpu none|80387`, `--cpu 386|486dx|586|686`, `--ram MB`, `--country 1|358`, `--utc-offset SECONDS`. Press `Ctrl+]` to exit terminal mode.

## 2. Booting PC OS images

| Command | Purpose |
|---|---|
| `pil --dos-console --boot IMAGE` | Boot a floppy or El Torito ISO image. |
| `pil --dos-console --boot-hd DISK [--cdrom ISO]` | Boot a fixed-disk image with optional read-only CD. |
| `pil --boot-probe IMAGE [--steps N] [--keys TEXT]` | Run a headless boot check and print the text screen. |
| `pil --new-hd-image FILE MEGABYTES` | Create an empty fixed-disk image (1–504 MB). |

Add `--hd-folder DIR` to expose a host folder as a FAT16 fixed disk, `--cow` to keep writes in RAM until exit, `--net` for RTL8139 networking, or `--rtc-year YEAR` for older OSes.

## 3. Linux ELF32 and Win32 PE32 user-mode runtimes

| Command | Environment variable | Notes |
|---|---|---|
| `pil --run-elf PATH [ARGS...]` | `PIL_LINUX_SYSROOT` | Runs static i386 `ET_EXEC` ELF32 binaries (`int 0x80` syscalls, paging, virtual `/dev/null`). Absolute paths resolve safely inside `PIL_LINUX_SYSROOT` when set. |
| `pil --run-pe PATH [ARGS...]` | `PIL_WIN32_DLL_PATH` | Runs i386 Win32 PE32 binaries. Core DLLs (`kernel32.dll`, `user32.dll`, `advapi32.dll`) use portable Rust builtins; other DLLs load and relocate as guest x86 code from the executable folder, `PIL_WIN32_DLL_PATH`, or cwd. |

## 4. Ahead-of-time native compilation

```sh
python tools/compile_application.py INPUT [--pil] [--output-dir DIR] [--force]
```

- Auto-selects `--emit-native-pil` (`PILIMG02` + `pil_run_application_v1`) for ELF32 and PE32 inputs, and supports `--pil` for DOS `.COM`/`.EXE`.
- Outputs `Native_<name>` (`.exe` on Windows) plus the shared library (`dine.dll` / `libdine.so` / `libdine.dylib`) and a `.native.json` manifest.
- Generated executables contain no DOS, Linux, Windows, or protocol logic; all OS services and modified-code fallbacks remain in the shared library.
- Keep the shared library beside the native executable. Build it alone with `cargo build --release --locked --lib --features dine-library`.

## 5. Guest environment installer (`tools/install_env.py`)

Pure Python 3.10+ stdlib utility for ISO 9660 (+ Rock Ridge), gzip/CPIO, FAT12/16/32, and directory sources:

```sh
python tools/install_env.py analyze SOURCE [--kind auto|tiny-linux|win95]
python tools/install_env.py install SOURCE --dest DIR [--profile minimal|standard|full] [--symlinks copy|auto|manifest] [--include-win16] [--force]
python tools/install_env.py check DIR
```

- For **Tiny Linux**, skips kernels, kernel modules, device nodes, and virtual mountpoints; copies symlinked libraries by default for cross-host portability.
- For **Win95**, skips VxDs, non-DLLs, Win16 `NE` binaries (unless `--include-win16`), and builtin-shadowed core DLLs so Rust builtins stay active.
- Writes self-locating `env.sh`, `env.ps1`, and `env.cmd` activation scripts with no hardcoded host paths.

## 6. Software downloads, containers, CP/M, and debugger

| Tool / Command | Purpose |
|---|---|
| `python tools/download_software.py --list` | List verified downloadable DOS, CP/M, and OS packages (`--unpack` extracts them). |
| `pil --dos-list IMAGE\|ZIP` | List entries in a FAT16 image or ZIP archive. |
| `pil --dos-extract IMAGE\|ZIP NEW_DIR` | Extract entries safely into a new directory. |
| `cargo run --release -p pil-z80 --example pil_cpm -- --dir ./cpm_disk` | Start the Z80/Z180 CP/M 2.2 runner. |
| `pil --repl [--load PATH]` | Interactive text debugger (`step`, `run`, `break`, `regs`, `mem`, `serial tx`, `quit`). |
| `pil --debug-service [--load PATH\|--dos PATH]` | Line-delimited JSON debugger service (used by `python tools/pil_debugger.py`). |

See [Runnable examples](EXAMPLES.md) and [Credits and provenance](CREDITS.md).
