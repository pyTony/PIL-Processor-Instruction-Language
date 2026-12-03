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
  and keep the `386` CPU profile as the strict default.

## Active roadmap — 486DX completion, post-486 CPU/FPU, and Windows/OS support

See [docs/development/486DX_SVGA_WINDOWS_PLAN.md](docs/development/486DX_SVGA_WINDOWS_PLAN.md).

### Completed baseline
- **486DX Stages 1–4:** `CpuModel` (`I386`/`I486Dx`), `EFLAGS.AC`, Stage 2 instructions (`BSWAP`, `XADD`, `CMPXCHG`, `INVLPG`, `INVD`, `WBINVD`), `CR0` (`NE`, `WP`, `AM`, `NW`, `CD`) / `CR3` (`PWT`/`PCD`), supervisor `CR0.WP` enforcement, native `#MF` (vector 16), and `#AC` (vector 17).
- **VESA VBE 2.0 SVGA (PR #342):** 4 MiB banked + LFB VRAM, `INT 10h AH=4Fh` (`4F00h`–`4F09h`), Win32/X11 SVGA rendering, and VBE mouse bounds.
- **`Setup` TUI scrolling:** viewport scrolling in `src/host/setup.rs`.
- **Standard 80387/486DX x87 instruction set:** complete, including `FLDL2T`, `FLDL2E`, `FST m32fp`, `FIST m16int`, `FIST m32int`, `FNOP`, `FDECSTP`, `FINCSTP`, `FFREE ST(i)`, `FPREM`, and `FPREM1`.

### 1. Finish 486DX Stage 5
- Regenerate `crates/pil-cpu/src/precompiled/forms.rs` / `common_forms.rs` with 486DX forms (`BSWAP`, `XADD`, `CMPXCHG` in compiled blocks; verify block termination on `INVLPG`/`INVD`/`WBINVD`).
- Add `EFLAGS.ID` (bit 21) and `CPUID` (`0F A2`, leaves 0/1).
- Sync `docs/development/486DX_SVGA_WINDOWS_PLAN.md` with current completion status.
- Bump workspace version past `0.38.0-alpha.1` (`Cargo.toml`, `crates/*/Cargo.toml`, `Cargo.lock`, and release/runtime delivery docs) at latest when 486DX is complete.

### 2. Post-486 x87 FPU (P6 / Pentium Pro + SSE3 + edge cases)
- `FCMOVcc ST(0), ST(i)` (`DA C0..DF`, `DB C0..DF`).
- `FUCOMI` (`DB E8..EF`), `FCOMI` (`DB F0..F7`), `FUCOMIP` (`DF E8..EF`), `FCOMIP` (`DF F0..F7`).
- `FISTTP` (`DF /1`, `DB /1`, `DD /1` — SSE3 truncating integer store).
- `FXSAVE` (`0F AE /0`) / `FXRSTOR` (`0F AE /1`).
- Remaining x87 edge cases currently returning `Outcome::Unsupported` (non-default rounding/precision control modes, denormal/unnormal/NaN/infinity paths on `FLD`/`FSTP m80` and math ops).

### 3. Post-486 CPU Profiles (Pentium / i586 -> P6 / i686)
*(Keep `CpuModel::I386` as the strict default.)*
- Extend `CpuModel` (`Pentium` / `P6` or `I586` / `I686`, CLI/config/session plumbing).
- **Pentium (i586):** `RDTSC` (`0F 31`) + `CR4.TSD`, `CMPXCHG8B m64` (`0F C7 /1`, `LOCK`-eligible), `CR4` (`VME`, `PVI`, `TSD`, `DE`, `PSE` 4 MiB pages), `RDMSR` (`0F 32`) / `WRMSR` (`0F 30`).
- **P6 / Pentium Pro (i686):** `CMOVcc r, r/m` (`0F 40..4F`), `UD2` (`0F 0B`), P6 x87 (`FCMOVcc`, `FCOMI*`/`FUCOMI*`), `CR4.PGE`, `RDPMC` (`0F 33`), optional `SYSENTER`/`SYSEXIT` (`0F 34`/`0F 35`).
- Optional SIMD later: MMX (`0F 60..7F` + `EMMS` `0F 77` aliasing x87 registers) -> SSE/SSE2.

### 4. Remaining PC / BIOS / SVGA Items (Protected-Mode Windows & 32-bit OSes)
- Soft reset & CMOS shutdown (`0Fh`): wire 8042 `FEh` and port `92h` bit 0 through `cmos_shutdown` (`05h`/`0Ah`).
- 32-bit port I/O: dword `IN`/`OUT` (`EAX, DX`) and `INSD`/`OUTSD` in `crates/pil-pc/src/ports.rs`.
- Configurable `--ram` (16–64+ MiB) and `INT 15h AX=E820h` alongside `AH=88h` / `AX=E801h`.
- BIOS `INT 15h AH=C0h` system configuration table.
- RTC periodic IRQ8 (CMOS status B `PIE` / status C read-to-clear) and PIC OCW3 special-mask mode.
- Optional: Tseng ET4000AX SVGA registers (`3CDh` + extended CRTC/TS/ATC); low-priority PS/2 AUX mouse (`IRQ12`, `INT 15h AH=C2h`).
- Target boot ladder: FreeDOS 1.4 / DOS -> Windows 3.1 Standard Mode (`win /s`) -> Windows 3.1 / WfW 3.11 386 Enhanced Mode (`win /3`) -> Windows 95.

## Longer-term follow-ons

- **VGA & Linux guests** ([docs/development/LINUX_BOOT_PLAN.md](docs/development/LINUX_BOOT_PLAN.md)):
  VGA Mode X (`vgatest` 6–8), 2-colour modes, SVGA chipsets and X under Linux;
  later Linux 2.0/2.2 with initrd and serial console.
- **Block compiler** ([docs/development/BLOCK_COMPILER.md](docs/development/BLOCK_COMPILER.md)):
  side exits past branches/stores within a single compiled block.
- **Processor independence**: a second ("canary") ISA on top of the shared
  machine layer.
