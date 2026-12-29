# Python extras

Normal operation of PIL and Dine needs **no Python**: building (`cargo build --release --locked`), running `pil` (`--pildos`, `--dos-console`, `--dos-text`, `--run-elf`, `--run-pe`, `--repl`, disk/archive utilities), running Z80/CP/M (`pil-z80`), and launching through `tools/PILdos.vbs`, `tools/PILdos.sh`, and `tools/PILmedia.vbs` all work on machines without Python installed.

The scripts listed below are **optional Python 3.10+ extras** using only the Python standard library (Tkinter is required only for the two optional desktop GUI frontends).

## 1. Ahead-of-time native application builder (`tools/compile_application.py`)

Wraps `pil --emit-native-pil` (or `--emit-native-application`), compiles the generated Rust crate with `rustc`, and places the shared `dine` library next to the resulting executable:

```sh
python tools/compile_application.py INPUT [--pil] [--output-dir DIR] [--force]
```

- Auto-selects `--emit-native-pil` (`PILIMG02` + `pil_run_application_v1`) for ELF32 and PE32 inputs, and supports `--pil` for DOS `.COM`/`.EXE`.
- Outputs `Native_<name>` (`.exe` on Windows) plus the shared library (`dine.dll` / `libdine.so` / `libdine.dylib`) and a `.native.json` manifest.

## 2. Guest environment installer (`tools/install_env.py`)

Analyzes, extracts, and verifies portable user-mode files from Tiny Linux (ISO 9660 + Rock Ridge, gzip/CPIO, folder) and Win95 (FAT12/16/32, folder) sources, writing self-locating `env.sh`, `env.ps1`, and `env.cmd` activation scripts:

```sh
python tools/install_env.py analyze SOURCE [--kind auto|tiny-linux|win95]
python tools/install_env.py install SOURCE --dest DIR [--profile minimal|standard|full] [--symlinks copy|auto|manifest] [--include-win16] [--force]
python tools/install_env.py check DIR
```

- For **Tiny Linux**, skips kernels, kernel modules, device nodes, and virtual mountpoints; copies symlinked libraries by default for cross-host portability.
- For **Win95**, skips VxDs, non-DLLs, Win16 `NE` binaries (unless `--include-win16`), and builtin-shadowed core DLLs so Rust builtins stay active.
- Writes self-locating `env.sh`, `env.ps1`, and `env.cmd` activation scripts with no hardcoded host paths.

## 3. Starter software downloader (`tools/download_software.py`)

Downloads and verifies starter DOS, CP/M, and OS packages listed in `docs/software/catalog.json`:

```sh
python tools/download_software.py --list
python tools/download_software.py freedos edit --unpack
```

## 4. Contained PIL Launcher, installer, and optional frontends

| Script | Purpose | Requirements |
|---|---|---|
| `launcher/PILlauncher.cmd`, `launcher/PILlauncher.sh`, `launcher/pil_launcher.py` | Graphical launcher with guest cards, snapshots, **Downloads…** (catalog downloader), and **Setup / Install…** (prerequisite checker, PIL `main` updater, builder, and shortcut maker). Falls back to `pil --launcher` when Python/Tk is unavailable. | Python 3.10+ with Tk |
| `launcher/pil_installer.py` | Headless CLI/backend for checking Rust/Cargo, C build tools, optional Python/Tk, and X11 headers; updating PIL `main`; and building `pil` / `pil_cpm`. Prerequisite installs require explicit confirmation (`--yes`). | Python 3.10+ stdlib |
| `launcher/make_launcher_shortcut.py` | Creates the single **PIL Launcher** desktop shortcut (using `launcher/icons/PILdos.ico` / `PILdos.png`). | Python 3.10+ stdlib |
| `tools/pil_debugger.py` | Optional Tk GUI debugger over `pil --debug-service`. | Python 3.10+ with Tk |
| `tools/dos_terminal.py` | Older Tk DOS terminal frontend (the Rust terminal/window via `pil --pildos` or `pil --dos-console` is the default). | Python 3.10+ with Tk |
| `tools/termux_web.py` | Browser-based DOS frontend for Android/Termux. | Python 3.10+ stdlib |

## 5. Optional build-freshness check

| Script | Purpose |
|---|---|
| `tools/runtime_startup.py` | Optional build-freshness check invoked by `PILbuild.cmd` and (only when Python is present) by `PILdos.sh`, `PILdos.vbs`, and `PILmedia.vbs`. |

See [PIL Launcher guide](../launcher/README.md), [Python examples](PYTHON_EXAMPLES.md), and [Usage reference](USAGE.md).
