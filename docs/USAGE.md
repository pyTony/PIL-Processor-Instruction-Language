# Usage reference

Use `pil --help` for the complete flag summary. Replace `pil` with `.\target\release\pil.exe` on Windows or `./target/release/pil` on Linux/macOS/Termux. Everything on this page runs without Python; see [Python extras](PYTHON_EXTRAS.md) for optional Python helper tools.

## Native profile launcher

Run `pil --launcher` to browse guest profiles in the folder containing
the selected PILdos configuration. Pass a directory to browse another
folder. Use `--tty` for a terminal or `--window` for a graphical build.

Choose a profile with the arrow keys and press Enter to start, or double-click
its name in the window. The preview shows the launch target, CPU speed,
keyboard, networking and disk write policy. A writable guest can change its
disk image. Enable **Discard writes** for a disposable boot session.

| Key | Action |
| --- | --- |
| N | Name a new profile and choose a DOS program, boot disk or saved machine |
| F2 | Edit the selected profile |
| F6 | Edit shared preferences in `pil.conf` or the file selected by `PIL_CONFIG` |
| F5 | Refresh the list of .conf files |
| Esc | Return or quit |

In the editor, press F2 to save or F10 to save and close. A value marked
**(shared)** is inherited. Delete a profile override to inherit it again.
Use `pil --pildos --shared [CONFIG]` to edit the shared settings directly.
Existing shortcuts and direct command-line launches still work.

The runtime mounts configured drives without installing development programs
or adding their directory to the guest PATH. Older profiles can retain the
own_programs key. It has no effect in runtime builds.

## 1. DOS sessions & configuration

Copy `pildos.conf.example` to `pildos.conf` and edit drive paths to point at your own local disk images or folders.

| Command | Purpose |
|---|---|
| `pil --pildos [CONFIG]` | Open the Rust setup screen and launch the configured program. |
| `pil --dos-text [OPTIONS] [PROGRAM]` | Run DOS in the current terminal (`--plain` forces UTF-8 transcript mode). |
| `pil --dos-console [--window\|--tty] [OPTIONS] [PROGRAM]` | Run DOS with keyboard/screen (`--window`: Win32 on Windows, X11 on Linux/Termux with `--features x11`). |

Useful DOS options: `--config FILE`, `--mount DIR`, `--args TEXT`, `--ansi`, `--mouse`, `--fpu none|80387`, `--cpu 386|486dx|586|686`, `--ram MB`, `--country 1|358`, `--utc-offset SECONDS`. Press `Ctrl+]` to exit terminal mode.

## 2. Booting PC OS images

| Command | Purpose |
|---|---|
| `pil --dos-console --boot IMAGE` | Boot a floppy or El Torito ISO image. |
| `pil --dos-console --boot-hd DISK [--cdrom ISO]` | Boot a fixed-disk image with optional read-only CD. |
| `pil-files --new-hd-image FILE MEGABYTES` | Create an empty fixed-disk image (1–504 MB). |

Add `--hd-folder DIR` to expose a host folder as a FAT16 fixed disk, `--cow` to keep writes in RAM until exit, `--net` for RTL8139 networking, or `--rtc-year YEAR` for older OSes.

## 3. Linux ELF32 and Win32 PE32 user-mode runtimes

| Command | Environment variable | Notes |
|---|---|---|
| `pil --run-elf PATH [ARGS...]` | `PIL_LINUX_SYSROOT` | Runs static i386 `ET_EXEC` ELF32 binaries (`int 0x80` syscalls, paging, virtual `/dev/null`). Absolute paths resolve safely inside `PIL_LINUX_SYSROOT` when set. |
| `pil --run-pe PATH [ARGS...]` | `PIL_WIN32_DLL_PATH` | Runs i386 Win32 PE32 binaries. Core DLLs (`kernel32.dll`, `user32.dll`, `advapi32.dll`) use portable Rust builtins; other DLLs load and relocate as guest x86 code from the executable folder, `PIL_WIN32_DLL_PATH`, or cwd. |

## 4. Ahead-of-time native emission

```sh
pil --emit-native-pil INPUT OUTPUT.rs
pil --emit-native-application INPUT OUTPUT.rs
cargo build --release --locked --lib --features dine-library
```

- `--emit-native-pil` emits OS-agnostic Rust source calling `pil_run_application_v1` in the shared `dine` library, together with a sidecar `.pilimg` (`PILIMG02`) image file.
- `--emit-native-application` prepares native application calls and relocated startup for supported inputs.
- Generated code contains no DOS, Linux, Windows, or protocol logic; all OS services and modified-code fallbacks remain in the shared library.
- Keep the shared library (`dine.dll` / `libdine.so` / `libdine.dylib`) beside the compiled native executable.
- For an automated wrapper that invokes `pil`, `rustc`, and copies the shared library, see [Python extras](PYTHON_EXTRAS.md).

## 5. Containers, CP/M, and debugger

| Command | Purpose |
|---|---|
| `pil-files --dos-list IMAGE\|ZIP` | List entries in a FAT16 image or ZIP archive. |
| `pil-files --dos-extract IMAGE\|ZIP NEW_DIR` | Extract entries safely into a new directory. |
| `pil-files --dos-unpack-drive IMAGE NEW_DIR` | Copy a FAT image into a new writable folder. |
| `cargo run --release -p pil-z80 --example pil_cpm -- --dir ./cpm_disk` | Start the Z80/Z180 CP/M 2.2 runner. |
| `pil --repl [--load PATH]` | Interactive text debugger (`step`, `run`, `break`, `regs`, `mem`, `serial tx`, `quit`). |
| `pil --debug-service [--load PATH\|--dos PATH]` | Line-delimited JSON debugger service. |

See [Python extras](PYTHON_EXTRAS.md), [Runnable examples](EXAMPLES.md), and [Credits and provenance](CREDITS.md).
