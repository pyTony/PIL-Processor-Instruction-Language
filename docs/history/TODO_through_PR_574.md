# Roadmap snapshot before the documentation reorganization

This preserves the earlier task list for reference. Some entries had already
shipped on dev when this snapshot was taken. See the [current TODO](../../TODO.md).

Current completed baseline and recent deliveries are tracked in
[docs/development/STATUS.md](../development/STATUS.md). The November 10
compiler TODO is archived at
[docs/history/precompiled/TODO_COMPILER_2026-11-10.md](../history/precompiled/TODO_COMPILER_2026-11-10.md).

## Standing rules

- PIL and Dine are always program-independent libraries, used the same way
  everywhere. No tool, build step, or CI job may produce an engine, backend,
  Dine library, or translator for one guest program
  (`tools/check_program_specific.py`). `Dine_<program>` launchers carry only a
  loader and the guest bytes.
- Keep paths portable everywhere (`tools/check_portable_paths.py --self-test`)
  and keep the `386` CPU profile as the strict default.

## Version milestones (`0.40`, `0.90`, `1.00`)

- **`0.40.0` — Complete 486DX PC Platform (Next Major Delivery to `main`):**
  486DX Stages 1–5 (`CPUID`, precompiled 486 forms), full 80387/486DX x87, VBE 2.0 SVGA, configurable `--ram` + `INT 15h AX=E820h`, large LBA28 file-backed fixed disks (>504 MiB) + `INT 13h` EDD (`AH=41h–48h`), ATAPI CD-ROM (El Torito ISO boot + data reads), 32-bit port I/O, `INT 15h AH=C0h`, 8259A PIC OCW3 special-mask mode, soft reset / CMOS `0Fh`, RTC periodic IRQ8; headline proof booting **Microcore Linux** (`i486DX`, 28 MiB min -> `--ram 32`) / **Tiny Core Linux** (`i486DX`, 46 MiB min, VBE 2.0 -> `--ram 64`) and/or Linux 2.x, plus Windows 3.1 Enhanced Mode / Windows 95 OSR2 (`--cpu 486dx --ram 32|64`).
- *Between `0.40` and `0.90` (`0.50`–`0.70`):*
  Native x86/x86-64 Hardware Oracle v2 (real-silicon differential fuzzing for post-486 extensions), Pentium/P6 (`i586`/`i686` + MMX — meeting Tiny Core's recommended **Pentium II + 128 MiB RAM + swap** tier, plus Windows 98 / ReactOS), FAT32/VFAT (and optional ext2) host folder bridges, and block-compiler side exits.
- **`0.90.0` — Feature-Complete Beta & API Freeze:**
  At least one second ("canary") non-x86 ISA (e.g. 6502, Z80, or RISC-V RV32I) on the shared PIL compiler, interpreter, and code generator (proving processor independence); full `386`/`486dx`/`i586`/`i686` + PC target matrix verified in CI (`SingleStepTests/80386` + Native Hardware Oracle v2 with 0 backend disagreements; DOS, Linux, and Windows 3.1/9x smoke tests); frozen `.pil` syntax, `pil-cpu`/`pil-pc`/`pil-bios` crate boundaries, `dine` C ABI, `PILAPP02` format, CLI flags, and `pildos.conf` schema; docs and Windows/Linux standalone packaging synced.
- **`1.0.0` — First Stable Release (Compatibility Promise):**
  `0.90` soak-tested with zero soundness regressions across the PIL interpreter, generated Rust backend, precompiled forms, and block compiler on Windows and Linux CI; SemVer backward-compatibility commitment for `.pil`, CLI/config, `PILAPP02`, and `dine` C ABI; clean reproducible `main` release artifacts.

## Active roadmap — toward `0.40` (486DX & PC platform) and beyond

See [docs/development/486DX_SVGA_WINDOWS_PLAN.md](../development/486DX_SVGA_WINDOWS_PLAN.md),
[docs/development/LINUX_BOOT_PLAN.md](../development/LINUX_BOOT_PLAN.md), and
[docs/development/HOST_CPU_ORACLE.md](../development/HOST_CPU_ORACLE.md).

### Completed baseline (`dev`)
- **486DX Stages 1–4:** `CpuModel` (`I386`/`I486Dx`), `EFLAGS.AC`, Stage 2 instructions (`BSWAP`, `XADD`, `CMPXCHG`, `INVLPG`, `INVD`, `WBINVD`), `CR0` (`NE`, `WP`, `AM`, `NW`, `CD`) / `CR3` (`PWT`/`PCD`), supervisor `CR0.WP` enforcement, native `#MF` (vector 16), and `#AC` (vector 17).
- **Display & VESA VBE 2.0 SVGA (PR #342 + Dec 7):** Full VGA modes `00h`–`07h` (including 40×25 text and monochrome `B0000h` mode `07h`), `0Dh`, `0Eh`, `10h`, `11h` (640×480 2-colour), `12h`, `13h` + Mode X unchained transition; VGA DAC colour paging (`1013h`/`101Ah`), grey-scale summing (`101Bh`), CRTC panning & `LINE_COMPARE` split-screen; 4 MiB banked + LFB VBE 2.0 SVGA (`4F00h`–`4F09h`, 23 modes up to 1280×1024×8 and 1024×768×32), Win32/X11 rendering, and VBE mouse bounds.
- **Audio & Timing (Dec 6–7):** OPL2 (AdLib) FM synthesis with unified Sound Blaster + OPL2 audio mixing, Sound Blaster 2.01 high-speed DMA (`90h`/`91h`) and `E7h` probe handling, PIT channel 0 binary mode 0 (`30h`), PIT channel 2 `OUT2` on port `61h`, and `--mhz MHz|max` / `mhz = ...` CPU speed throttling.
- **DOS Fixed Disk & EDD 2.1 (PRs #358–#360):** `--hd-image` fixed disk 80h in DOS mode (INT 13h, ATA `1F0h`–`1F7h`/`3F6h`, IRQ14), in-memory images up to 16,383 cylinders (~7.8 GiB) with BIOS geometry translation and `INT 13h` EDD `AH=41h/42h/43h/48h`, plus ROM copyright banner at `F000:E000`.
- **Standard 80387/486DX x87 instruction set (PR #347):** complete, including `FLDL2T`, `FLDL2E`, `FST m32fp`, `FIST m16int`, `FIST m32int`, `FNOP`, `FDECSTP`, `FINCSTP`, `FFREE ST(i)`, `FPREM`, and `FPREM1`.
- **Second ("canary") non-x86 ISA — Z80 / Z180 + CP/M 2.2 (PRs #350, #351, #353, #354, #356, #357):** extracted ISA-agnostic `pil-ir` crate, added `pil-z80` (Z80 + Z180 `ED` instructions), interactive CP/M 2.2 console/CCP shell with BDOS/BIOS parity, `CPU`/`TIME` commands, and shortcut creator (`docs/Z80_CPM.md`).
- **`Setup` TUI scrolling:** viewport scrolling in `src/host/setup.rs`.

### 1. Staged branches awaiting merge into `dev`
- **`feat/configurable-ram-e820`:** `--ram` / `ram=` (`2..=1024` MiB, default `16`), dynamic TLB table tracking above 16 MiB, `Ram::resize`, and real-mode `INT 15h AX=E820h` 20-byte ARD map.
- **486DX Stage 5 (`CPUID`):** `EFLAGS.ID` (bit 21), `CPUID` (`0F A2`, leaves 0/1), precompiled 486DX forms (`crates/pil-cpu/src/precompiled/forms.rs` / `common_forms.rs`), workspace version `0.39.0-alpha.1` (plus sync of `docs/development/486DX_SVGA_WINDOWS_PLAN.md`).

### 2. `0.40` PC / BIOS / Storage Platform (486DX, Tiny Core Linux, KolibriOS, Win3.1/Win95)
- Lazy file-backed fixed disks (read/write sectors on demand without loading whole >504 MiB images into host RAM) and remaining `INT 13h` EDD subfunctions (`AH=44h, 47h, 49h`) plus `--hd-image` in `--dos-session`/`--dos-text`.
- ATAPI CD-ROM on secondary IDE (ISO 9660 / El Torito `no-emul` & floppy-emul CD boot + data reads) and optional direct Linux `bzImage` + `initrd` boot helper (`vmlinuz` + `core.gz`).
- 32-bit port I/O (`IN EAX, DX` / `OUT DX, EAX` / `INSD` / `OUTSD`) in `crates/pil-pc/src/ports.rs`.
- BIOS `INT 15h AH=C0h` system configuration table.
- [x] 8259A PIC OCW3 special-mask mode, including simultaneous ISR selection (`0x6B`).
- Soft reset & CMOS shutdown (`0Fh`): wire 8042 `FEh` and port `92h` bit 0 through `cmos_shutdown` (`05h`/`0Ah`).
- RTC periodic IRQ8 (CMOS status B `PIE` / status C read-to-clear).
- Optional: Tseng ET4000AX SVGA registers (`3CDh` + extended CRTC/TS/ATC); PS/2 AUX mouse (`IRQ12`, `INT 15h AH=C2h`).
- Target boot ladder (`--cpu 486dx --ram 32|64`): FreeDOS 1.4 / DOS -> KolibriOS -> Windows 3.1 Standard (`win /s`) -> Windows 3.1 / WfW 3.11 386 Enhanced (`win /3`) -> Microcore Linux (28 MiB min / `--ram 32`) -> Tiny Core Linux (46 MiB min / `--ram 64`, VBE 2.0) / Linux 2.x -> Windows 95 OSR2.

### Open GitHub issues
- **#143:** Coordination: PILdos documentation, DOS services inventory and regression tests.
- **#214:** PILdos: diagnose FreeDOS EDIT typing latency vs responsive Turbo Pascal IDE.
- **#234:** PILdos: Turbo C++ 3 DPMI-hosted `TC.EXE` fails DOS memory allocation on launch.

### 3. `0.50`–`0.90` Native Hardware Oracle v2, Post-486 CPU/FPU, Filesystems, and Canary ISA
*(Keep `CpuModel::I386` and `16 MiB` RAM as strict defaults.)*
- **Native x86/x86-64 Hardware Oracle v2** ([docs/development/HOST_CPU_ORACLE.md](../development/HOST_CPU_ORACLE.md)): build ahead of post-486 ISA work; dynamic executable-buffer trampoline with `FXSAVE`/`FXRSTOR`, 8 GPRs, `EFLAGS`, and dirty-RAM diffing across PIL interpreter, generated/block-compiled Rust, and real x86 silicon (Windows x64 + Linux x64 RWX trampoline for 64-bit-valid post-486 forms; optional Linux `compat32` `CS=0x23` trampoline or `i686` helper for 32-bit-only forms and 32-bit `FNSTENV`/`FSAVE` layouts).
- **Post-486 CPU Profiles (Pentium / `i586` -> P6 / Pentium II / `i686` + MMX):**
  - Extend `CpuModel` (`I586` / `I686`, CLI/config/session plumbing).
  - **Pentium (`i586`):** `RDTSC` (`0F 31`) + `CR4.TSD`, `CMPXCHG8B m64` (`0F C7 /1`, `LOCK`-eligible), `CR4` (`VME`, `PVI`, `TSD`, `DE`, `PSE` 4 MiB pages), `RDMSR` (`0F 32`) / `WRMSR` (`0F 30`).
  - **P6 / Pentium II (`i686`):** `CMOVcc r, r/m` (`0F 40..4F`), `UD2` (`0F 0B`), P6 x87 (`FCMOVcc`, `FCOMI*`/`FUCOMI*`), `CR4.PGE`, `RDPMC` (`0F 33`), optional `SYSENTER`/`SYSEXIT` (`0F 34`/`0F 35`), and **MMX** (`0F 60..7F` + `EMMS` `0F 77` aliasing x87 registers) -> optional `SSE`/`SSE2` later.
  - Recommended Tiny Core configuration target (`--cpu pentium2 --ram 128` + swap on LBA28 disk), plus Windows 98 and ReactOS.
- **Post-486 x87 & Edge Cases:** `FCMOVcc ST(0), ST(i)` (`DA C0..DF`, `DB C0..DF`), `FUCOMI`/`FCOMI`/`FUCOMIP`/`FCOMIP`, `FISTTP` (`DF /1`, `DB /1`, `DD /1`), `FXSAVE`/`FXRSTOR` (`0F AE /0` & `/1`), plus remaining `Outcome::Unsupported` x87 rounding/precision/denormal edge cases.
- **Host Filesystem Bridges:** FAT32 + VFAT long filenames (and optional ext2) in `src/containers.rs` / `src/host/folder_disk.rs`.
- **VGA & Linux guests** ([docs/development/LINUX_BOOT_PLAN.md](../development/LINUX_BOOT_PLAN.md)): VGA Mode X (`vgatest` 6–8), 2-colour modes, SVGA chipsets, and X under Linux.
- **Block compiler** ([docs/development/BLOCK_COMPILER.md](../development/BLOCK_COMPILER.md)): side exits past branches/stores within a single compiled block.
- **Processor independence (`0.90` gate):** a second ("canary") non-x86 ISA on top of the shared PIL core and machine layer, plus frozen APIs/formats before `1.00`.

### Performance & Responsiveness
- **Phase 1 (this PR):**
  - [x] Raise `DecodeCache` and `Blocks` capacities (`32K` -> `128K`, lazily allocated) and preserve distinct physical-frame variants across `CR3` context switches in paged OSes.
  - [x] Track `Ram::video_generation()` + `Vga::render_hash()` so `WindowFront::present()` skips unchanged graphics frames without pixel conversion, allocation, full-frame compare, or clone; use slice-zipped scanline loops in `desktop_vbe_frame`.
- **Phase 2 (in progress):**
  - [ ] Off-thread framebuffer pixel conversion & scaling on the window thread (2nd host core) and helper-thread NAT/audio I/O polling.
  - [x] Deadline-driven/adaptive device polling in `run_with_backend_inner` (4096-step stride on host clock when audio is idle, 512 when audio DMA is active, 256 deterministic without host clock).
  - [x] Compact flat `NativeStep` instruction array inside `Blocks` (eliminate per-step `Rc<Decoded>` / `Operation::Pil` indirection in `Blocks::enter()`).
  - [x] Larger TLB (`256` -> `4096`) / MicroTLB (`32` -> `64`) and lock-free `Rtl8139::has_work_hint()` idle check.
- **Phase 3 (longer term):**
  - [ ] Program-independent tiered runtime JIT lowering hot PIL blocks to native host machine code on a background thread while the main thread runs precompiled forms.
