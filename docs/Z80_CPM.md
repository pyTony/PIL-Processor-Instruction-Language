# Z80 CPU Canary and CP/M 2.2 Testing Setup

This guide explains how to set up and run the `pil-ir` / `pil-z80` tests and the
interactive CP/M 2.2 runner (`pil_cpm`) on any fresh Windows or Linux machine,
without requiring a pre-existing `z80-cpm` installation.

## Prerequisites

- Rust toolchain (`cargo` and `rustc`, edition 2021)
- A clone of this repository (`dev` branch)

No Python or third-party CP/M system image is required for the built-in tests or
to start an empty CP/M disk directory.

## 1. Built-in unit, exhaustive `DAA`, and codegen parity tests

Run the ISA-agnostic IR tests and the Z80 / CP/M suite from the repository root:

```sh
cargo test -p pil-ir -p pil-z80
```

This runs:
- **`pil-ir` (2 tests):** data-driven `IsaSpec` / `FlagSpec` validation and
  shared interpreter vs `rustc`-compiled codegen parity on a synthetic ISA.
- **`pil-z80` (35 tests):** Z80 opcode, flag, index-register (`IX`/`IY`),
  block-instruction (`LDIR`/`CPIR`), `RLD`/`RRD`, I/O, `IM 1/2`, `NMI`, `EI`
  delay, T-state timing, Z180 `ED` instructions and 1 MiB MMU banking,
  exhaustive 65,536-input `DAA`, `rustc`-compiled Rust codegen parity across
  `isa/z80/*.pil`, ISO 646-FI / CP437 / keymap console checks, BDOS/BIOS calls,
  and built-in CCP shell commands.

To also verify that the shared `pil-ir` engine matches `pil-cpu` bit-for-bit
on the existing x86 descriptions in `isa/i386/*.pil`:

```sh
cargo test -p pil-cpu pil_ir_parity_tests
```

## 2. Setting up a standalone CP/M disk directory from scratch

Third-party CP/M software is kept outside the repository. On a fresh machine you
can create either a single flat drive folder or a multi-drive directory tree
with CP/M user areas (`0`–`15`).

### Option A: Single flat drive folder (`--dir`)

Every file in the folder is visible on drive `A:`:

```sh
mkdir cpm_disk
cargo run --release -p pil-z80 --example pil_cpm -- --dir ./cpm_disk --time
```

### Option B: Multi-drive directory with user areas (`--disk`)

Create one subfolder per drive letter (`A`..`P`). Creating a `0` subfolder
enables CP/M user areas (`A/0`, `A/1`, ... `A/15`) on that drive:

**Linux / macOS:**

```sh
mkdir -p cpm_disks/A/0 cpm_disks/B/0
cargo run --release -p pil-z80 --example pil_cpm -- --disk ./cpm_disks --time
```

**Windows PowerShell:**

```powershell
New-Item -ItemType Directory -Force cpm_disks\A\0, cpm_disks\B\0 | Out-Null
cargo run --release -p pil-z80 --example pil_cpm -- --disk .\cpm_disks --time
```

> **Note:** Once `A/0` exists on a drive, files placed directly in `A/` are not
> visible to CP/M (the shell warns on startup and lists them). Put `.COM` and
> data files inside `A/0/` (user 0), `A/1/`, etc.

### Interactive shell & CLI options

Omitting `PROGRAM` opens the built-in `A0>` prompt. In addition to the file
commands, the shell supports `CPU Z80|Z180` to select the CPU model (with
`Z180` also enabling the 1 MiB MMU, and `CPU` printing the active MMU mapping)
and `TIMING ON|OFF` to control per-program timing summaries.
`TIMING` without an argument reports the current setting. `TIME` displays
the most recent program's timing report; `TIME ON|OFF` remains as a
compatibility form for controlling automatic summaries.
`HELP` lists the complete command set, including `SPEED`, `KEYMAP`, and
`EXIT`, plus `;` command chaining and `#` comments:

```sh
# One-shot command execution without entering the interactive prompt:
cargo run --release -p pil-z80 --example pil_cpm -- --disk ./cpm_disks -c "DIR A0:"

# Run one program directly (mounts its folder automatically if not already mapped):
cargo run --release -p pil-z80 --example pil_cpm -- --disk ./cpm_disks --time ./cpm_disks/A/0/MYPROG.COM
```

Useful flags:
- `--cpu z80|z180`: select CPU model (default `z80`; `z80` runs plain Z80, while `z180` enables Z180 `ED` instructions and the 1 MiB MMU).
- `--drive X=DIR`: mount an extra drive letter (`A`..`P`).
- `--charset fi|cp437`: ISO 646-FI 7-bit letters or 8-bit CP437 box graphics.
- `--backspace bs|del`: Backspace sends `^H` (`08h`) or `DEL` (`7Fh`).
- `--startup FILE`: run shell commands from `FILE` on startup (defaults to
  `STARTUP.CPM` on `A0:` if present).
- `--speed MHz|full` / `--mhz MHz`: throttle simulated Z80 clock speed (e.g.
  `--speed 4`) or set the reference clock for `--time` (default `4.0` MHz).
- `Ctrl+]` or `F12`: immediately stop a running program in raw terminal mode.

## 3. Running external Z80 instruction exercisers (`ZEXDOC` / `ZEXALL`)

Frank Cringle's public Z80 instruction exercisers (`zexdoc.com` for documented
flags, `zexall.com` for all flags including undocumented `X`/`Y` bits) are
available from standard CP/M / Z80 test archives (or assembled from
`zexdoc.mac` / `zexall.mac`).

1. Copy `zexdoc.com` and/or `zexall.com` into `./cpm_disks/A/0/` (or `./cpm_disk/`).
2. Run in `--release` mode:

```sh
cargo run --release -p pil-z80 --example pil_cpm -- --disk ./cpm_disks --time ./cpm_disks/A/0/zexdoc.com
cargo run --release -p pil-z80 --example pil_cpm -- --disk ./cpm_disks --time ./cpm_disks/A/0/zexall.com
```

In `--release`, full `ZEXDOC` executes ~5.76 billion instructions (~46.7 billion
T-states, 67/67 `OK`) in roughly 3 minutes on a modern desktop CPU.

## 4. Optional: Building Z80 C benchmarks with `z80-cpm`

If you want to compile and run the C benchmarks (such as Whetstone) on a fresh
machine without copying prebuilt binaries:

1. Clone [`pyTony/z80-cpm`](https://github.com/pyTony/z80-cpm) alongside this
   repository (requires Python 3; `cc.py` installs `uc80`/`um80` on first use):

```sh
git clone https://github.com/pyTony/z80-cpm ../z80-cpm
```

2. Build a **plain Z80** binary with `--cpu z80` (or build a Z180 binary and pass `--cpu z80|z180` to `pil_cpm` to match):

```sh
python ../z80-cpm/cc.py ../z80-cpm/whetstone.c --cpu z80 -o ../z80-cpm/whetstone-z80.com
```

3. Run it under `pil_cpm` (add `--cpu z180` or select `CPU Z180` in the shell for Z180 binaries):

```sh
cargo run --release -p pil-z80 --example pil_cpm -- --dir ../z80-cpm --time ../z80-cpm/whetstone-z80.com
```

## 5. Architecture scope and Z180 status

- **Z80:** The standard Z80 instruction set and the documented/common
  undocumented forms listed above are supported.
- **Z180 instructions & 1 MiB MMU (implemented):** `--cpu z180` or `CPU Z180`
  enables the `ED`-prefixed Z180 instruction set (`IN0`/`OUT0`, `TST` register,
  `(HL)`, and immediate, `TSTIO`, `MLT`, `SLP`, and
  `OTIM`/`OTIMR`/`OTDM`/`OTDMR`) and the 1 MiB logical-to-physical MMU (256 x
  4 KiB pages mapped into the 64 KiB address space via internal I/O ports `38h`
  `CBR`, `39h` `BBR`, and `3Ah` `CBAR`, defaulting to `CBAR=0xF0`, `BBR=0`,
  `CBR=0` for Common 0 / Bank / Common 1). Switching `CPU Z80`/`Z180` preserves
  registers and counters; loading a new program resets `CBAR/BBR/CBR` to
  `F0h/00h/00h` while preserving 1 MiB physical RAM. On a plain Z80, Z180 `MLT`
  encodings overlap undocumented `NEG` aliases, and executing a Z180-only
  opcode prints a one-time hint to run with `--cpu z180` / `CPU Z180`.
- **Outside current Z180 scope:** On-chip Z180 peripherals beyond the MMU
  (ASCI serial, PRT timers, DMA, CSIO, and `ICR` internal I/O relocation; MMU
  ports are fixed at `38h`–`3Ah`).
