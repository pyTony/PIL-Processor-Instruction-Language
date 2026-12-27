# Runnable examples

All examples run from the root of a built PIL checkout using only the `pil` executable and standard shell commands — no Python required. Replace `./target/release/pil` with `.\target\release\pil.exe` on Windows PowerShell.

## 1. Create and run a minimal DOS `.COM` program

This original 17-byte program prints `OK` and exits with status `42`:

**Windows (PowerShell):**

```powershell
$bytes = [byte[]]@(0xba,0x0c,0x01,0xb4,0x09,0xcd,0x21,0xb8,0x2a,0x4c,0xcd,0x21,0x4f,0x4b,0x0d,0x0a,0x24)
[IO.File]::WriteAllBytes("hello.com", $bytes)
.\target\release\pil.exe --dos-text --plain hello.com
```

**Linux / macOS / Termux:**

```sh
printf '\xba\x0c\x01\xb4\x09\xcd\x21\xb8\x2a\x4c\xcd\x21OK\r\n$' > hello.com
./target/release/pil --dos-text --plain hello.com
```

Prints `OK` and exits with code `42`.

## 2. Start the interactive DOS setup screen or boot a PC image

```powershell
Copy-Item pildos.conf.example pildos.conf
.\target\release\pil.exe --pildos
```

Or boot an image directly (use `--cow` to keep disk writes in RAM until exit):

```sh
./target/release/pil --dos-console --boot path/to/boot.img
./target/release/pil --dos-console --boot-hd path/to/disk.img --cdrom path/to/disc.iso --cow
```

## 3. Run a static i386 Linux ELF32 or Win32 PE32 executable

```sh
# Static i386 Linux ELF32 (optional sysroot for absolute paths)
PIL_LINUX_SYSROOT=path/to/sysroot ./target/release/pil --run-elf path/to/static_i386_elf arg1

# Win32 i386 PE32 (optional folder of guest DLLs)
PIL_WIN32_DLL_PATH=path/to/win95_dlls ./target/release/pil --run-pe path/to/win32_app.exe
```

## 4. Emit OS-agnostic native Rust code and build the shared `dine` library

```sh
./target/release/pil --emit-native-pil hello.com out.rs
cargo build --release --locked --lib --features dine-library
```

`--emit-native-pil` writes `out.rs` (calling `pil_run_application_v1` in the shared `dine` library) and a sidecar `out.pilimg` (`PILIMG02`).

## 5. Inspect and extract FAT16 / ZIP containers

```sh
./target/release/pil-files --dos-list image.img
./target/release/pil-files --dos-extract image.img unpacked
./target/release/pil-files --dos-unpack-drive image.img writable_drive
./target/release/pil-files --check-hd disk.img
```

## 6. Step a raw x86 binary in the built-in debugger

This 5-byte binary writes `A` (`0x41`) to serial port `0xE9` and halts:

**Windows (PowerShell):**

```powershell
$bytes = [byte[]]@(0xb0,0x41,0xe6,0xe9,0xf4)
[IO.File]::WriteAllBytes("tiny.bin", $bytes)
.\target\release\pil.exe --repl --load tiny.bin
```

**Linux / macOS / Termux:**

```sh
printf '\xb0\x41\xe6\xe9\xf4' > tiny.bin
./target/release/pil --repl --load tiny.bin
```

Inside the debugger, try `step`, `regs`, `run`, `serial tx`, and `quit`.

## 7. Run the Z80 / CP/M 2.2 shell

```sh
cargo run --release -p pil-z80 --example pil_cpm -- --dir ./cpm_disk
```

See [Usage reference](USAGE.md) for all commands and [Credits and provenance](CREDITS.md) for release metadata.
