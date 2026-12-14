# TODO

Current completed baseline and recent deliveries are tracked in
[docs/development/STATUS.md](docs/development/STATUS.md). The November 10
compiler TODO is archived at
[docs/history/precompiled/TODO_COMPILER_2026-11-10.md](docs/history/precompiled/TODO_COMPILER_2026-11-10.md).

## Standing rules

- PIL and Dine are always program-independent libraries, used the same way
  everywhere. No tool, build step, or CI job may produce an engine, backend,
  Dine library, or translator for one guest program
  (`tools/check_program_specific.py`). `Dine_<program>` launchers carry only a
  loader and the guest bytes.
- Keep paths portable everywhere (`tools/check_portable_paths.py --self-test`)
  and keep the `386` CPU profile and `16 MiB` RAM as strict defaults.

## Version milestones (`0.40`, `0.90`, `1.00`)

- **`0.40.0` — Complete 486DX PC Platform (Next Major Delivery to `main`; `0.40.0-alpha.1` on `dev`):**
  Complete the remaining PC/BIOS/storage gaps (general 32-bit port I/O, 8259A
  OCW3 special-mask mode, 8042/port `92h` soft reset through CMOS `0Fh`, BIOS
  `INT 15h AH=C0h`/`AH=C2h`, remaining `INT 13h` EDD subfunctions) on top of
  the merged 486DX/586/686, VBE 2.0 SVGA, configurable `--ram` + `E820`,
  file-backed disks, ATAPI/El Torito CD-ROM, RTC `IRQ8`, PS/2 AUX mouse, and
  RTL8139 networking baseline; deliver `0.40.0` to `main`.
- *Between `0.40` and `0.90` (`0.50`–`0.70`):*
  Native x86/x86-64 Hardware Oracle v2 (real-silicon differential fuzzing for
  post-486 extensions), remaining Pentium/P6 (`i586`/`i686`) + MMX + P6 x87
  instructions, FAT32/VFAT (and optional ext2) host folder bridges, Linux X /
  SVGA follow-ons, and block-compiler side exits.
- **`0.90.0` — Feature-Complete Beta & API Freeze:**
  Full `386`/`486dx`/`586`/`686` + Z80/Z180 ("canary" ISA, already landed) + PC
  target matrix verified in CI (`SingleStepTests/80386` + Native Hardware
  Oracle v2 with 0 backend disagreements; DOS, CP/M, Linux, and Windows 3.1/9x
  smoke tests); frozen `.pil` syntax, `pil-ir`/`pil-cpu`/`pil-z80`/`pil-pc`/
  `pil-bios` crate boundaries, `dine` C ABI, `PILAPP02` format, CLI flags, and
  `pildos.conf` schema; docs and Windows/Linux standalone packaging synced.
- **`1.0.0` — First Stable Release (Compatibility Promise):**
  `0.90` soak-tested with zero soundness regressions across the PIL
  interpreter, generated Rust backend, precompiled forms, and block compiler on
  Windows and Linux CI; SemVer backward-compatibility commitment for `.pil`,
  CLI/config, `PILAPP02`, and `dine` C ABI; clean reproducible `main` release
  artifacts.

## Active roadmap — toward `0.40` release and beyond

See [docs/development/486DX_SVGA_WINDOWS_PLAN.md](docs/development/486DX_SVGA_WINDOWS_PLAN.md),
[docs/development/LINUX_BOOT_PLAN.md](docs/development/LINUX_BOOT_PLAN.md), and
[docs/development/HOST_CPU_ORACLE.md](docs/development/HOST_CPU_ORACLE.md).

### Completed baseline (`dev`, `0.40.0-alpha.1` through PR #436)
- **486DX Stages 1–5 + early `i586`/`i686` profiles:** `CpuModel` (`386`
  default, `486dx`, `586`, `686`), `EFLAGS.AC`/`ID`, `CPUID`, `BSWAP`, `XADD`,
  `CMPXCHG`, `INVLPG`, `INVD`/`WBINVD`, `CR0` (`NE`, `WP`, `AM`, `NW`, `CD`),
  `CR3` (`PWT`/`PCD`), supervisor `CR0.WP`, native `#MF` (vector 16), `#AC`
  (vector 17), precompiled 486 forms, plus `RDTSC`, `RDMSR`/`WRMSR`, `CR4`,
  `CMPXCHG8B` (`isa/i586/`), and `CMOVcc` (`isa/i686/`).
- **Configurable RAM & `E820`:** `--ram` / `ram=` (`2..=1024` MiB, default
  `16`), dynamic TLB tracking above 16 MiB, `Ram::resize`, and `INT 15h`
  `AX=E820h` / `AX=E801h` / `AH=88h`.
- **Storage & Boot (PRs #358–#360, #379, #386, #399–#402, #423, #436):**
  Lazy random-access file-backed fixed disks (`crates/pil-pc/src/storage.rs`),
  `INT 13h` EDD 2.1 (`AH=41h/42h/43h/48h`), ATAPI CD-ROM on secondary IDE
  (`IRQ15`, `--cdrom`, El Torito floppy and no-emul boot), BIOS POST reset
  vector (`F000:E05B`), `INT 15h AH=4Fh` keyboard intercept, and ROM copyright
  banner at `F000:E000`.
- **Display & VESA VBE 2.0 SVGA:** Full VGA modes `00h`–`07h` (including
  40×25 text and monochrome `B0000h` mode `07h`), `0Dh`, `0Eh`, `10h`, `11h`
  (640×480 2-colour), `12h`, `13h` + Mode X unchained transition; DAC colour
  paging (`1013h`/`101Ah`), grey-scale summing (`101Bh`), CRTC panning &
  `LINE_COMPARE` split-screen; 4 MiB banked + LFB VBE 2.0 SVGA
  (`4F00h`–`4F09h`), Win32/X11 rendering, VBE mouse bounds, and mode-12h
  planar pointer/raster-cursor fixes.
- **Audio, Timing, Input & Networking:** OPL2 (AdLib) FM synthesis + Sound
  Blaster 2.01 high-speed DMA (`90h`/`91h`), PIT mode 0 / read-back / `OUT2`,
  RTC periodic `IRQ8` (`Status B PIE/UIE/SQWE`, `Status C` read-to-clear), COM1
  serial mouse (`IRQ4`), PS/2 AUX mouse (8042 `A7h`/`A8h`/`A9h`/`D4h`, `IRQ12`,
  delta packets), PCI RTL8139 Ethernet NIC + NAT (`--net`), and `--mhz`
  throttling.
- **Standard 80387/486DX x87 instruction set:** complete (including `FPREM`,
  `FPREM1`, `FLDL2T`, `FLDL2E`, `FST`/`FIST`, `FDECSTP`/`FINCSTP`, `FFREE`,
  `FNOP`).
- **Second ("canary") non-x86 ISA — Z80 / Z180 + CP/M 2.2:** ISA-agnostic
  `pil-ir` crate, `pil-z80` (Z80 + Z180 `ED` instructions and MMU), interactive
  CP/M 2.2 console/CCP with ANSI/Nordic character support, `CPU`/`TIME`
  commands, and shortcut creator (`docs/Z80_CPM.md`).
- **Console, Diagnostics & Performance (PRs #371–#378, #380–#381, #425–#435):**
  `Setup` TUI viewport scrolling, console UTF-8 text capture (`Ctrl+Shift+F11`),
  live title performance & per-drive disk indicators, CSV performance logging &
  graphing, `PIL_SERVICE_TRACE` / `pit_trace`, protected-mode `#GP` selector
  context, stop-transition diagnostics, and redesigned `DecodeCache`/`Blocks`.

### 1. Remaining `0.40` PC / BIOS / Storage Platform items
- General 32-bit port I/O (`IN EAX, DX` / `OUT DX, EAX` / `INSD` / `OUTSD`)
  outside the RTL8139 I/O BAR in `crates/pil-pc/src/ports.rs`.
- 8259A PIC OCW3 special-mask mode (`0x48` / `0x68`) in `crates/pil-pc/src/pic.rs`.
- Soft reset & CMOS shutdown (`0Fh`): wire 8042 `FEh` and port `92h` bit 0
  through `cmos_shutdown` (`05h`/`0Ah`).
- BIOS `INT 15h AH=C0h` (system configuration table) and `AH=C2h` (PS/2
  pointing-device BIOS).
- Remaining `INT 13h` EDD subfunctions (`AH=44h, 47h, 49h`), `--hd-image` in
  `--dos-session`/`--dos-text`, and optional direct Linux `bzImage` + `initrd`
  boot helper (`vmlinuz` + `core.gz`).
- Optional: Tseng ET4000AX SVGA registers (`3CDh` + extended CRTC/TS/ATC).
- Target boot ladder (`--cpu 486dx|586|686 --ram 32|64`): FreeDOS 1.4 / DOS ->
  KolibriOS -> Windows 3.1 Standard (`win /s`) -> Windows 3.1 / WfW 3.11 386
  Enhanced (`win /3`) -> Microcore / Tiny Core Linux / Linux 2.x -> Windows 95
  OSR2 -> ReactOS.
- Sync `docs/development/STATUS.md` and `docs/development/486DX_SVGA_WINDOWS_PLAN.md`
  with PRs #374–#436, then deliver `0.40.0` to `main`.

### Open GitHub issues
- **#143:** Coordination: PILdos documentation, DOS services inventory and regression tests.
- **#214:** PILdos: diagnose FreeDOS EDIT typing latency vs responsive Turbo Pascal IDE.
- **#234:** PILdos: Turbo C++ 3 DPMI-hosted `TC.EXE` (loader/startup/allocation fixes landed in PRs #374–#375 and #408–#409; DPMI host still open).

### 2. `0.50`–`0.90` Native Hardware Oracle v2, Post-486 Completion, Filesystems, and API Freeze
- **Native x86/x86-64 Hardware Oracle v2** ([docs/development/HOST_CPU_ORACLE.md](docs/development/HOST_CPU_ORACLE.md)):
  dynamic executable-buffer trampoline with `FXSAVE`/`FXRSTOR`, 8 GPRs,
  `EFLAGS`, and dirty-RAM diffing across PIL interpreter, generated/block-compiled
  Rust, and real x86 silicon (Windows x64 + Linux x64; optional Linux `compat32`
  or `i686` helper for 32-bit-only forms).
- **Remaining `i586`/`i686` CPU, P6 x87 & MMX:**
  - `CR4` feature semantics (`VME`, `PVI`, `TSD`, `DE`, `PSE` 4 MiB pages, `PGE`),
    `UD2` (`0F 0B`), `RDPMC` (`0F 33`), optional `SYSENTER`/`SYSEXIT` (`0F 34`/`0F 35`),
    and **MMX** (`0F 60..7F` + `EMMS` `0F 77` aliasing x87 registers) -> optional `SSE`/`SSE2` later.
  - P6/post-486 x87: `FCMOVcc` (`DA C0..DF`, `DB C0..DF`), `FUCOMI`/`FCOMI`/
    `FUCOMIP`/`FCOMIP`, `FISTTP` (`DF /1`, `DB /1`, `DD /1`), `FXSAVE`/`FXRSTOR`
    (`0F AE /0` & `/1`), plus remaining `Outcome::Unsupported` x87 edge cases.
  - Recommended Tiny Core tier (`--cpu 686 --ram 128` + swap), Windows 98, and ReactOS.
- **Host Filesystem Bridges:** FAT32 + VFAT long filenames (and optional ext2)
  in `src/containers.rs` / `src/host/folder_disk.rs`.
- **Linux graphics follow-on** ([docs/development/LINUX_BOOT_PLAN.md](docs/development/LINUX_BOOT_PLAN.md)):
  SVGA chipsets and X under Linux.
- **Block compiler** ([docs/development/BLOCK_COMPILER.md](docs/development/BLOCK_COMPILER.md)):
  side exits past branches/stores within a single compiled block.
- **API & format freeze (`0.90` gate):** freeze `.pil`, workspace crate
  boundaries, `dine` C ABI, `PILAPP02`, CLI flags, and `pildos.conf` schema
  ahead of `1.0.0`.
