# Development history and verification records

The [active roadmap](../../TODO.md) tracks remaining work. The
[archive index](../history/plans/README.md) maps superseded proposals to their replacements.
See [recent merges](../../RECENT.md) and the [documentation index](../README.md)
for current development context. Entries below describe the dated revision or
run, not a claim about the latest checkout.

## Reference baseline — 27 December 2026

- [PC boot](../BOOT.md) now includes PIIX3 IDE, PCI audio, optional RTL8139
  I/O and MMIO, ACPI root bridge resources and RTC alarms. See the
  [guest validation plan](PC_VALIDATION.md) for checks still outstanding.
- The 686 profile gained x87 conditional moves and comparisons that set
  integer flags. [Block execution](BLOCK_COMPILER.md) uses larger caches,
  flat native steps and adaptive polling. Native windows skip unchanged
  graphics frames.
- [FAT imports](../CONTAINERS.md) preserve valid VFAT names. The
  [DOS drive guide](../DRIVE_D.md) covers writable copies.
- [Native applications](../NATIVE_APPLICATIONS.md) share a loader interface
  for DOS, static i386 ELF32 and Win32 PE32. New examples include
  [console filters](../../programs/win95/filters/README.md) and
  [MDView](../../programs/mdview/README.md).

The entries below retain their original dates and test results.

# Windows 95 OSR2 Python 2.0 Lispy benchmark — 28 December 2026

Manual local baseline run inside a Windows 95 OSR2 windowed MS-DOS Prompt on a
Windows release build of `pil` (`0.51.0-alpha.1`, `dev` prior to Stage 1A/1B
GPU display merges; `win95.conf` with `cpu=686`, `--window`, `--net`). Third-party
guest disk image and Python 2.0 stay outside Git.

- Guest command: `D:\>python20\python lis20.py` (`'import site' failed; use -v for traceback`)
- Guest interpreter: `Python 2.0 (#8, Oct 16 2000, 17:27:58) [MSC 32 bit (Intel)]`
- Benchmark: Lispy Fibonacci benchmark (recursive Scheme interpreter in Python 2.0)

| Call | Result | Time |
| --- | ---: | ---: |
| `fib(5)` | `5` | `0.110 s` |
| `fib(10)` | `55` | `1.150 s` |
| `fib(12)` | `144` | `2.960 s` |
| `fib(15)` | `610` | `12.250 s` |
| `fib(18)` | `2584` | `51.800 s` |
| `fib(20)` | `6765` | `139.890 s` |

Manual observation only (not an automated CI benchmark), recorded as a baseline
for comparing future CPU and display changes.

# PIL_SERVICE_TRACE snapshot reports its result — 10 December 2026

Tony saw no snapshot after closing the window of a ReactOS boot and could not
tell whether the build was old or the write failed. `trace_snapshot_at_end`
now prints "Saved PILdos-snapshots.jsonl" or the error on stderr.

Cloud Linux: cargo check only; not run on Windows.
# PIL_SERVICE_TRACE also records the PIT ports — 10 December 2026

Tony's ReactOS LiveCD (default entry "LiveCD (Debug)", `--boot ...iso --cpu 686`)
never leaves a blank text screen. His snapshots show 0008:80260B10 running
`sub eax,1; jnz` with EAX counting down from about 2^32 (a stall entered with
a count of 0), over billions of steps. ReactOS's generic HAL sets that count
by calibrating against PIT channel 0, and a scale factor of 0 means it found
nothing. Not yet shown: why; this adds the evidence.
- `PIL_SERVICE_TRACE=1` (and the host menu's service trace) now also records
  guest accesses to PIT ports 40h, 42h and 43h: the first 96 and the last 96,
  each with direction, port, value and the PIT clock it saw, plus a total, as
  `pit_trace` in PILdos-snapshots.jsonl (null while the trace is off).
- crates/pil-pc ports.rs `Speaker::enable_pit_trace`, `pit_trace_json`.

Cloud Linux, debug: cargo check passes; new test
pit_trace_is_off_until_enabled_and_keeps_first_and_last_accesses passes. Not run:
ReactOS (no image here), Windows, the whole suite.

# PIL_SERVICE_TRACE snapshot also when the window is closed — 10 December 2026

Tony: ReactOS LiveCD (`--boot ...iso --cpu 686`) stays at a `_` prompt; with
`PIL_SERVICE_TRACE=1` PILdos-snapshots.jsonl never changed, because the
snapshot was written only when the program exited or stopped, not when the
window was closed or Ctrl+] pressed (a guest that loops never stops).
- host/console.rs: closing the window, Ctrl+] and the terminal quit now call
  `trace_snapshot_at_end` too.

Cloud Linux: change is three call sites; not run (no ReactOS image here), not
run on Windows.

# PIL_SERVICE_TRACE: the service trace without the host menu — 8 December 2026

Tony: Turbo C++ 3 and Turbo Debugger, started from the Retro menu, ended with
exit code 8 / "INT 2f, AH=fb"; the host menu (Diagnostics > Trace BIOS ... calls)
is not at hand there, and no snapshot was made.
- `PIL_SERVICE_TRACE=1` (any value) in the environment of `pil`: the INT
  10h/16h/21h service trace is on from the first instruction (console.rs
  `run_on`), and a snapshot is appended to PILdos-snapshots.jsonl when the
  program ends or stops (`trace_snapshot_at_end`). Works for the Retro browser,
  `--dos-console` and PILdos launches alike.
- The trace now also records INT 2Fh (DPMI and installation checks).
- Not done: a DPMI host (TC.EXE, TCC.EXE, TLINK.EXE need one: issue #234);
  the INT 2Fh AX=FB42h check is answered by 2418517 on dev.

Cloud Linux, debug: builds; not run on Windows, not run with Turbo C++.

# OPL2/SB 2.01 audio, PIT mode 0, VGA modes 07h/11h & DAC paging — 7 December 2026

Audio, timer, VGA, and DOS compatibility updates on `dev` (`965373b`..`eccb4be`):
- **Audio & timing:** OPL2 (AdLib) FM synthesis with unified SB/OPL2 mixing, overlapping SB DMA fix, SB 2.01 high-speed 8-bit DMA (`90h` auto-init, `91h` single-cycle), and `E7h` ESS AudioDrive probe ignored with empty reply buffer (`crates/pil-pc/src/soundblaster.rs`). PIT channel 0 binary mode 0 (`30h`, interrupt on terminal count) in `crates/pil-pc/src/pit.rs`.
- **VGA display & BIOS:** Modes `00h`/`01h` (40×25 text) desktop scanout, mode `07h` (80×25 monochrome text at `B0000h`, CRTC `3B4h`, cursor `0B0Ch`), and mode `11h` (640×480 2-colour VGA graphics at `A0000h`, `9600h` regen, plane-0 enable, BIOS pixel and 8×16 text support). VGA `INT 10h AH=10h` DAC colour paging (`1013h`/`101Ah`), grey-scale summing (`101Bh`), and `BL`-indexed `1010h`/`1015h` (ignoring nonzero `BH`). CRTC horizontal/vertical pixel panning, `LINE_COMPARE` split-screen, and `3DAh` hblank width fix.
- **Console, debugger & DOS multiplex:** `--mhz MHz|max` / `mhz = ...` CPU speed throttle and host-menu speed presets; `pil --debug-service --dos PROGRAM`; unclaimed `INT 2Fh` installation checks for `AX=FB42h` (`BX=0014h`/`1001h`) and `AX=4000h`/`4010h`.
- **CI:** Updated `programs/dos/versions.sha256` (`MOUSETEST.COM`, `opl_test.asm`, `opl_test.com`) and gated `Session::screen_at_origin` for non-X11 Linux builds.

Local Windows: `dos::tests` (233), `dos::vectors_tests` (38), `pil-bios` (6), `pil-pc` (43) pass; `cargo check --release --locked` 0 warnings; portable-path and program-specific checks pass.

# A fixed disk for DOS programs, and disks over 504 MiB — 5 December 2026

Tony: Speedsys 4.78 stopped at its disk tests because Dine's DOS mode had no
disk for INT 13h or the ATA ports; he also wanted images larger than the old
504 MiB limit.
- `pil --dos-console PROGRAM --hd-image DISK`: the image is attached as fixed
  disk 80h next to Dine's DOS (`pil_bios::boot::attach_fixed_disk`): INT 13h,
  the AT controller (1F0h-1F7h, 3F6h, no longer tied to a booted machine),
  the INT 41h table, BDA 0040:0075 and CMOS see it, written sectors go back
  to the file. DOS keeps its own drives (`--mount`, image `C=`); the disk is
  not a DOS drive, so DOS and the raw disk never write the same FAT.
- IRQ14 in DOS mode: Speedsys stopped after 4,691,853 steps on "INT 76h handler at 0000:0000 is outside the running program" (it starts the controller with interrupts on and has no INT 76h). `attach_fixed_disk` now points a zero INT 76h at a BIOS handler (F000 stub: sets 0040:008E bit 7, EOI to slave and master PIC, IRET; `vectors::hook_disk_irq`); a program's own vector is kept.
- Images up to 16383 cylinders (about 7.8 GiB; 16 heads, 63 sectors, held in
  memory) instead of 1024. INT 13h reports a disk over 1024 cylinders with
  the usual translation (32, 64, 128, then 255 heads, 63 sectors, at most 1024
  cylinders, `Disk::bios_geometry`); AH=41h, 42h, 43h and 48h (EDD 2.1: LBA
  read and write through a disk address packet, drive parameters) reach all
  of it. The AT controller keeps 16 heads (CHS) and LBA.
- Speedsys's stray full-height cyan lines (VGA mode 12h, 640x480; they appear
  once the benchmark moves on, not at startup; DOSBox-X does not draw them):
  FIXED: the cause was not video. Speedsys scans F000:0000..FFFA for a
  "198x,"/"199x," copyright string and, when it finds none, skips a POP DS
  and keeps DS=F000, which corrupts its box heights. The ROM now carries
  "PIL BIOS (C) 1994, PIL" at F000:E000 (rom_font.rs; test
  rom_has_a_copyright_year_string_that_dos_rom_scanners_find; found by Tony and
  Gemini). Earlier reading: planar write, latch and register code was read against the
  VGA rules and found consistent. New diagnostic: host menu > Diagnostics >
  "Trace writes to planar video columns 6,22,38,49,65 (slow)" records the
  first 48 writes to those byte columns, rows 370-429 (below the drawn boxes),
  with CS:IP, value, map mask, GC registers and latches, as `planar_trace` in
  PILdos-snapshots.jsonl (`Ram::start_planar_trace`; blocks are bypassed while
  it is on). With `PIL_PLANAR_MASK=FILE` (640x480 bytes, 2 = pixel that
  must not get cyan; Tony's mask from DOSBox-X) it records instead the cyan
  writes (set/reset 11) that hit such pixels, with registers, SS and 256 code
  bytes and 64 stack bytes at the site (`code_dumps`). Test: planar_trace_records_only_chosen_columns_and_rows_with_the_site.
- Not done: `--hd-image` in `--dos-session` and `--dos-text`; AH=44h, 47h and
  49h; images read from the file as needed instead of whole; whether Speedsys
  now gets past its disk tests (not run; it is not in the repo).

Cloud Linux, debug: 840 + 307 + 39 + 25 + 5 + 2 Rust tests pass, 2 ignored
(2 new in tests/unit/dos_ata.rs: a DOS program's fixed disk through INT 13h,
CMOS and IDENTIFY; a 1100-cylinder disk translated to 32 heads, AH=41h, 48h,
42h of the last sector and a read past the end); the controller test now
says "answers only with a fixed disk". Portable-path, program-specific and
layer checks pass. Not run: release, Windows, Speedsys, a program writing
through INT 43h.

# Speedsys: INT 13h seek and unknown video modes no longer stop the run — 4 December 2026

Tony's Speedsys 4.78 run (stop log) ended on INT 13h AH=0Ch and, earlier, on
INT 10h AL=7Fh.
- INT 13h AH=0Ch, 0Dh, 10h, 11h and 14h (seek, alternate reset, ready test,
  recalibrate, diagnostics) with no BIOS disk return AH=00h, CF=0, as the AT
  disk BIOS does for calls that move no data (crates/pil-bios/src/services.rs).
- INT 10h AH=00h with a mode number the VGA BIOS does not define (not 0-7,
  0Dh-13h) leaves the mode and screen alone; defined modes this model lacks
  (0, 1, 7) still stop (console.rs).
- Not done: DOS open of a host file over 16 MiB (still stops); the stray
  full-height lines in Speedsys's VESA screen (stride table checked, looks
  right; planar 4bpp and bank handling unchecked).

Local Linux, debug: new test bios_seek_succeeds_and_unknown_video_modes_are_ignored
passes; dos::tests 231 pass. Not run: Speedsys itself, release, Windows.

# Native PIL applications run their compiled blocks: dispatch, verifier, metadata — 4 December 2026

Review of `--emit-native-pil` (#332 and later), asked for by Tony.
- Dispatch: with a compiled backend, the shared block engine chained blocks
  for a whole 256-step slice whenever the slice began away from a compiled
  block start, so hot loops ran 25-33% compiled (loop bodies of 3 and 4
  instructions); with `PIL_PRECOMPILED=off` it was 99%. The fallback now runs
  one shared block per pass (src/dos.rs), so the next compiled start is seen.
  Untested: programs that are mostly not compiled may chain less.
- tests/integration/verify_native_application.py asserts `pil_compiled_instructions` for
  `--pil` builds; `native_total_instructions` also counts the shared engine.
- `.native.json` of a `--pil` build described the older shared-forms path.
- Not fixed: data written inside the span of compiled code (min to max byte)
  makes every dispatch compare the whole span; 21x slower with the shared
  engine off (9.5 s against 0.44 s, debug). Refreshing the stamp did not help
  (the store itself changes it); per-code-line stamps are the likely fix.

Cloud Linux, debug: loop fixture compiled share 25% -> 99% (5,181,491 of
5,242,947), exit codes unchanged; verify_native_application.py passes; 0
rustc warnings. Not run: the whole suite, release builds, Windows.

# Fused INC/DEC branches keep the carry of the previous block — 28 November 2026

Review of 8ad623e (pack 32-bit Jcc, fuse AddLazy/LogicLazy branches, add
MicroTlb), asked for by Tony.
- Bug: 8ad623e lets `CompareBranch` fuse ADD, INC, DEC and logic
  instructions with their Jcc. A block that is only the pair (`dec ecx; jnz
  loop`) has no instruction before it, so the engine did not write out the
  flags the previous block left pending, and the pair's own lazy flags
  (`write_cf: false` for INC and DEC) replaced them: CF read as it was before
  the earlier compare. `MOV CX,5; MOV AX,1; MOV BX,2; CMP AX,BX; JNE +0 |
  DEC CX; JNZ +0 | SBB DX,DX` left DX=FFFFh in the interpreter and 0000h with
  blocks. CMP, SUB, ADD and logic pairs write CF themselves and are as before.
- Fix: `CompareBranch::keeps_carry` (ADD or SUB with `write_cf: false`); the
  engine calls `LazyFlags::flush_cf_only` before such a pair when the block
  has no instructions before it. A block with a prefix already flushed.
- Test: `fused_inc_and_dec_branches_keep_the_carry_of_the_previous_block` in
  tests/unit/precompiled.rs: DEC and INC with CF 1, INC with CF 0 after a
  stale STC, DEC ECX with JNZ rel32; each with and without blocks, the pair
  asserted fused, and the per-slice states compared. It fails (DX=0000h
  against FFFFh) without the engine change.
- Not changed: `Ram` equality now includes the MicroTlb entry (a cache, not
  machine state); `Tlb` compares always equal for that reason.

Cloud Linux, debug: 18 `precompiled` tests pass (1 new) and the pil-cpu
`compare_branch` tests pass; the new test fails without the engine change
(DX 0000h against FFFFh); 0 rustc warnings (`cargo check --locked`);
portable-path, program-specific and layer checks pass; docs/SHA256SUMS
regenerated (it was out of date on dev). Not run: the whole test suite,
release builds (pil-cpu runs the cloud host out of memory in release), the
x86_64-pc-windows-gnu check and any DOS program by hand. The `--emit-native-pil`
emitter of #332 was not reviewed.

# 80387 IRQ13 exceptions and x87 instructions inside blocks — 25 November 2026

Follow-on to Linux boot plan milestone 5 (`docs/history/plans/LINUX_BOOT_PLAN.md`).
- `crates/pil-cpu/src/fpu_math.rs`, `crates/pil-cpu/src/fpu_present.rs`:
  complete unmasked 80387 exceptions on the AT `ERROR#` / `IRQ13` path when
  `error_irq` is set: stack underflow/overflow (`IE|SF`, `C1`), invalid
  operation (`0/0`, `Inf/Inf`, `0*Inf`, `Inf-Inf`, SNaN, unnormals, ordered
  NaN compare, out-of-range `FISTP`/`FBSTP`), denormalized operand (`DE` on
  subnormal `m32`/`m64` and 80-bit denormals), `FXTRACT` zero-divide (`ZE`),
  register overflow/underflow (`OE`/`UE` with `+/-24576` exponent bias
  adjustment), memory `FSTP m32/m64` pre-write `OE`/`UE`, and post-write
  `PE` across `FSTP`/`FISTP`/`FBSTP`/`FSIN`/`FCOS`/`F2XM1`/`FRNDINT`/`FYL2XP1`.
  No-wait control forms (`FNINIT`, `FNCLEX`, `FNSTSW`, `FNSTCW`, `FNSTENV`,
  `FNSAVE`) do not stall on `BUSY#` before `OUT F0h`.
- `crates/pil-cpu/src/block_compiler/engine.rs`, `src/dos.rs`: run 80387
  escapes (`D8h..DFh`) and `WAIT` (`9Bh`) inside run-time blocks (guarded by
  `fpu_present` and `SegmentState::same_code_context`), ending a block on
  x87 memory stores, preserving exact `pil_steps` and mnemonic counts, and
  returning immediately to the outer loop on `ErrorSignalled` (raising slave
  PIC IRQ5 for `IRQ13`) or pre-execution `#NM`/`BUSY#`/faults.

Local Windows, release: 1,088 Rust tests pass, 2 ignored (`761` in `pil`,
`292` in `pil-cpu`, `35` in `pil-pc`); `forms.rs` current (`5,369` forms);
`0` rustc warnings (release, `dine-library`, `compact-interpreter`, tests);
`--selftest`, `--numeric-test`, `--verify-backends`, `verify_dine_library.py`,
`verify_mandel_cga.py` and `verify_mandel_vga.py` pass; portable-path,
program-specific, layer and CI checks pass. MCC Interim Linux 1.0+ (`gcc
2.5.8` `-O2`, `tools/mcc/mandel.txt` with `--fpu 80387`): `./mandel i 500`
runs `205.51M` steps in `6.21 s` (`33.1M` steps/s, `sum 15564`); `./mandel
f 100` runs `44.51M` steps in `1.57 s` (`28.4M` steps/s, `sum 15584`, up
from `3.7M` steps/s).
# Protected-mode and 32-bit-stack precompiled forms — 25 November 2026

Linux boot plan milestone 5 (`docs/history/plans/LINUX_BOOT_PLAN.md`).
- `form_machines` (`src/lib.rs`) and `FILLS` (`crates/pil-cpu/src/precompiled/mod.rs`)
  now enumerate 16-bit real mode, 32-bit protected mode with a 32-bit stack,
  16-bit ring-3 protected mode, real mode with a 32-bit stack, and `[ESP]`
  SIB addressing (`5,369` unique native forms in
  `crates/pil-cpu/src/precompiled/forms.rs`, up from `2,685`).
- `Blocks` (`crates/pil-cpu/src/block_compiler/engine.rs`, `src/dos.rs`) also
  runs in raw ROM mode (`--run-rom`), excluding only video MMIO
  (`A0000h..BFFFFh`) since Dine installs no BIOS/DOS stubs in `rom_mode`.

Local Windows, release: 1,084 Rust tests pass, 2 ignored (`757` in `pil`,
`292` in `pil-cpu`, `35` in `pil-pc`, including >20,000 real- and
protected-mode form equivalence cases, paged 32-bit `Mode::Required`
verification, and a real-to-protected ROM+RAM block test); `forms.rs`
current (`5,369` forms); `0` rustc warnings (release, `dine-library`,
`compact-interpreter`); `--selftest`, `--numeric-test`, `--verify-backends`
and `verify_dine_library.py` pass; portable-path, program-specific, layer
and CI checks pass. `test386` completes all 33 POST stages (`76,115,423`
instructions) in `6.13 s` vs `33.82 s` with `PIL_PRECOMPILED=off` (stdout
and stderr bit-for-bit identical); MCC Interim Linux 0.99 reaches its
install menu (`200M` steps) under `PIL_PRECOMPILED=required` with zero
interpreter fallbacks (`9.59 s` vs `64.07 s` with `PIL_PRECOMPILED=off`).
# The BIOS as its own crate, default library builds, and FreeDOS kernel boot — 24 November 2026

Step 3c of the staged library split (#311 folders, #312 pc::Machine, #313
pil-cpu, #315 pil-pc), plus default Cargo library builds and Milestone 2's
FreeDOS kernel boot check.
- `crates/pil-bios` (library `pil_bios`, depends on `pil-cpu` and `pil-pc`
  only): `block_move`, `boot` (`Machine<Bios>` and `setup_boot`), `color_text`,
  `console`, `disk`, `graphics_text`, `int09`, `int14`, `planar`, `rom_font`,
  `services` (`INT 08h/10h/11h/12h/13h/14h/15h/16h/18h/19h/1Ah/1Ch`, timer and
  RTC helpers) and `vectors`, moved with `git mv`. `pil_bios::Bios` implements
  `pil_pc::Firmware`. DOS `CON` character I/O, Ctrl-C checks and `ANSI.SYS`
  live in `src/dos/console.rs`; the host boot-probe runner and `folder_disk`
  live in `src/host/`. `tools/check_layers.py` checks both `pil-pc` and
  `pil-bios`.
- Cargo builds all workspace libraries (`pil_cpu`, `pil_pc`, `pil_bios`,
  `dine`) and the `dine` C ABI shared library by default (`default =
  ["dine-library"]` in `Cargo.toml`; `tools/build_termux.sh` keeps
  `--no-default-features` for low-memory CLI builds).
- Real FreeDOS 1.4 kernel boot (`FD14LITE.img`, local copy, outside the repo):
  boots `KERNEL.SYS` 2043 -> `HimemX 3.38` (Fast A20, 46 disk buffers in HMA)
  -> `FreeCom 0.86` (`XMS_Swap`) -> `FDCONFIG.SYS`/`FDAUTO.BAT` and the
  FreeDOS 1.4 installer menus, and exits cleanly with `No - Return to DOS`.
  Added `INT 1Ah AH=01h` (set system tick counter), `INT 10h
  AX=1101h/1102h/1104h` (load ROM 8x14/8x8/8x16 font into plane 2 block BL),
  `guest_keymap` BIOS ASCII bytes for `\b`/`\e`, `\t` in probe scripts, and
  `boot::screen_lines` `p.booted` CRTC start origin.

Local Windows, release: 1,082 Rust tests pass, 2 ignored (752 in pil, 3 in
pil-bios, 35 in pil-pc, 292 in pil-cpu); 0 rustc warnings (default release,
`--no-default-features`, `compact-interpreter`); `verify_dine_library.py`,
`verify_mandel_cga.py`, `verify_mandel_vga.py`, layer/portable-path/
program-specific checks, CI unit tests and `export_runtime.py --verify` pass.
# An X11 window for the Linux guest: --window on Linux and Termux:X11 — 26 November 2026

Tony, on Termux (Android) with the booted MCC Linux, asked for a GUI for the
guest and has Termux:X11 installed. Until now `--window` was Win32 only; on
Linux and Termux the console was the terminal (`--tty`, graphics as
half-block characters). The same console loop now has an X11 window.
- `--features x11` (optional, off by default; pure Rust x11rb 0.14, no
  libX11; Cargo.lock gains gethostname, x11rb, x11rb-protocol):
  `pil --dos-console --window` opens an X11 window. src/dine_x11.rs takes the
  `Frame` and `Input` of dine_window and the Windows window's place in
  host/console.rs, so a booted machine gets what Windows gets: the text page
  from the CRTC registers at VGA resolution, the VGA and svgalib graphics
  modes, whole-number scaling, selection, the physical keys as key edges
  (Shift, Ctrl, Alt, E0h keys, F-keys, a held key's repeats) and the mouse;
  Dine's DOS gets BIOS words from the same keys.
- src/dine_x11_keys.rs (pure, its tests run in every build): X key code
  (evdev + 8) to Windows-style vk, set-1 scan code and E0h flag, and the
  text from the X layout (levels 1-4 and AltGr, Caps, NumLock on the keypad,
  Ctrl+letter control codes, dead keys).
- Connection: `DISPLAY` (`:0` if unset); Termux keeps the server's socket
  under `$TMPDIR/.X11-unix`, which is tried when the stock lookup fails. A
  24-bit TrueColor screen is needed. XKB detectable auto-repeat is switched
  on: without it a held key came as release/press pairs, two edges each.
- Clipboard through `termux-clipboard-get`/`-set`, `wl-copy`/`wl-paste`,
  `xclip` or `xsel`, whichever exists. The host menu, drive/media commands
  and the tty-to-window graphics upgrade stay Windows only. cfg sites that
  said `windows` for the window now say `any(windows, all(unix,
  feature = "x11"))`; Windows behaviour is unchanged.
- tests/integration/verify_x11_window.py (by hand; needs Xvfb and python-xlib, skips
  without them): an original boot sector that polls port 60h and prints each
  byte, keys pressed through XTEST, the screen read back from the window and
  recognised against src/bios/font8x16.txt. docs/DOS_CONSOLE.md has the new
  "Linux and Termux:X11 window" section, BOOT.md and `--help` follow.

Cloud Linux, release: 1083 Rust tests pass, 2 ignored (6 new, in
dine_x11_keys; 1085 with `--features x11`); 0 rustc warnings (release,
release with x11, dine-library); portable-path, program-specific and layer
checks pass; export_runtime.py --verify passes. Under Xvfb (24-bit):
verify_x11_window.py passes: a, Shift+a, Up, Ctrl+c, F1, Delete, right Ctrl
and keypad Enter reach a booted machine as 1E 9E / 2A 1E 9E AA / E0 48 E0 C8
/ 1D 2E AE 9D / 3B BB / E0 53 E0 D3 / E0 1D E0 9D / E0 1C E0 9C, a held key
gives repeated makes and one break, closing the window ends pil. Also run:
MANDVGA.COM (640x480x16, colours and caption right), a key exiting it, a
tiny DOS program echoing typed `aA@3nS`, a drag selection (inverted, cleared
by Ctrl+Shift+C), resize (fits with proportions kept), the Termux-style
socket under TMPDIR, and the error with no X server. Not run: a real
Termux:X11 or Android, MCC Linux itself (its images are not in the cloud;
the boot sector stands in), svgalib in the window, the clipboard tools (none
installed here), sound, the DOS mouse driver through the window. The
x86_64-pc-windows-gnu check could not run (the cloud cannot download that
Rust target); the Windows code paths are only re-gated, and CI covers them.

# The machine as its own crate: crates/pil-pc — 24 November 2026

Step 3b of the staged library split Tony chose (#311 folders, #312
pc::Machine, #313 pil-cpu). No behaviour change.
- crates/pil-pc (library `pil_pc`, depends on pil-cpu only): src/pc.rs is
  its lib.rs and src/pc/*.rs its modules (moved with `git mv`); items are
  `pub` (were `pub(crate)`). The pil package names it as its module `pc`
  (`pub(crate) use pil_pc as pc`), so `pc::Machine` paths are unchanged.
  The compiler now keeps the machine from naming DOS, BIOS or front ends;
  tools/check_layers.py checks crates/pil-pc/src.
- Rust allows no inherent `impl` on another crate's type: the methods Dine
  added to `Loaded` (enqueue_key, ctrl_break, select_xms, select_fpu,
  set_rtc_year) are the trait `dos::LoadedOps`, imported where called;
  with_upper_memory is a function in dos.rs.
- `History::len` (tests only) is behind pil-pc's `test-support` feature (a
  dev-dependency of pil). export_runtime, ci_changes (and its test) and the
  architecture and Linux boot plan docs follow the paths.
  Next: the BIOS apart from Dine's DOS, then the BIOS as a crate.

Cloud Linux, release: 1075 Rust tests pass, 2 ignored (748 in pil, 292 in
pil-cpu, 35 in pil-pc; the same tests as before); forms.rs current (2,685
forms); 0 rustc warnings (release, dine-library, compact-interpreter);
x86_64-pc-windows-gnu cargo check (release, tests, dine-library) clean;
portable-path, program-specific and layer checks and the CI tool tests
pass; export_runtime.py --verify (standalone build, debugger, DOS hello, ZIP) passes. No program was run by hand.
# The CPU core as its own crate: crates/pil-cpu — 24 November 2026

Step 3a of the staged library split Tony chose (#311 folders, #312
pc::Machine). No behaviour change.
- Cargo workspace: the `pil` package (library `dine`, executable `pil`)
  and its member crates/pil-cpu (library `pil_cpu`): PIL parser,
  interpreter and emitter (the former first 2,400 lines of src/lib.rs),
  decoder (guest.rs), memory and paging, segments, privilege, tasks, the
  80387, decode cache, trace, precompiled forms and run-time blocks
  (sites, codegen, guards, engine). `cargo test` at the top runs both.
- src/lib.rs re-exports the core as its crate root (`pub(crate) use
  pil_cpu::*`), so `crate::memory::Ram` and the like are unchanged. Core
  items are `pub` (were private or `pub(crate)`).
- The core names no PC, BIOS or DOS module (the compiler enforces it now).
  The machine the precompiled forms are enumerated in is a parameter of
  `precompiled::emit`, given by `form_machines` in src/lib.rs; forms.rs
  changed only in its header path and `pub static FORMS`.
- Unit tests that load programs through Dine (fpu, precompiled, block
  guards and plans) stay in the pil package; helpers only tests use are
  behind pil-cpu's `test-support` feature (a dev-dependency of pil).
- `--emit-precompiled-forms crates/pil-cpu/src/precompiled/forms.rs
  --check` in CI; export_runtime, ci_changes, runtime_startup,
  check_program_specific, .gitattributes and the docs follow the paths.
  Next: the machine (src/pc) as a crate, then the BIOS apart from DOS.

Cloud Linux, release: 1073 Rust tests pass, 2 ignored (781 in pil, 292 in
pil-cpu; the same tests as before); forms.rs current (2,685 forms); 0
rustc warnings (release, dine-library, compact-interpreter);
x86_64-pc-windows-gnu cargo check (release, tests, dine-library) clean;
portable-path, program-specific and layer checks pass; export_runtime.py
--verify (standalone build, debugger, DOS hello, ZIP) passes. No program
was run by hand.
# Terminal keys into a booted machine are key presses — 24 November 2026

Tony, MCC Linux 1.0 in `pil --dos-console --tty --boot` on Termux: at the
login prompt Backspace showed ^? and the up arrow ^[[A. The bytes were
not passed through: crossterm turns them into keys, and Backspace already
arrived as key 0Eh. Linux 1.0's keymap makes it DEL, and MCC's getty
erases on DEL but echoes it as ^? (and an arrow as ^[[A), as on a PC.
What --tty did get wrong in a booted machine: each key went to IRQ1 as
the bare scan code of its BIOS word, so Shift, Ctrl and Alt were lost
(capitals, shifted symbols, Ctrl+C), symbols used US key positions
whatever `--guest-keymap` said, and the cursor block went as keypad keys
without E0h.
- host_console::typed: in a booted machine a terminal key becomes key
  edges (guest_keymap::key_edges): Ctrl, Alt and Shift held around the
  key, characters on the guest layout (as a paste), control codes as Ctrl
  and the letter, arrows/Home/End/PgUp/PgDn/Ins/Del as E0h keys, F1-F12.
  Dine's DOS still gets BIOS words. The window's own scan codes are
  unchanged.
- guest_keymap::edges: BS and DEL are Backspace (0Eh), ESC is Esc. Probe
  scripts gain `\b` (Backspace) and `\e` (Esc) in `type`.

Cloud Linux, release: 1075 Rust tests pass, 2 ignored (2 new); 0 rustc
warnings; portable-path, program-specific and layer checks pass. Tony's
MCC 1.0 images (nocdboot, a copy of his hd40.img) through the probe:
`xx\b\broot\r` logged in as root (echo "xx^?^?root"), `echo abcd\b\bXY`
printed abXY. The terminal itself and Termux were not driven here (no
Android in the cloud); arrows reach Linux only through --tty, untested.

# Machine apart from Dine's DOS and BIOS: pc::Machine and Firmware — 24 November 2026

Step 2 of the staged library split Tony chose (#311 was step 1). No
behaviour change.
- src/pc.rs: `pc::Machine<F>` holds the CPU, RAM, segment state, FPU,
  devices, disks (pc/disks.rs, from bios/disk.rs), decode cache, blocks and
  history (pc/history.rs, from dos/), with `dos:F` for what runs on it.
  `dos::Loaded` is `Machine<Dos>`, so `p.x` and `p.dos.x` stay as they were.
- `pc::Firmware`, implemented by `Dos`, answers the three device events
  whose effect depends on the firmware: whether keys go through IRQ1 to a
  program's INT 09h handler, how an IRQ is delivered, and the VGA
  controller ports (BIOS-mode rules outside a booted machine).
- INT 14h moved to bios/int14.rs, the AUX device to dos/aux_device.rs and
  the BIOS INT 09h handler to bios/int09.rs; the PIT tick sampling and the
  JSON quote moved into pc. Unit tests of pc devices that load programs
  through Dine (ata, fdc, keyboard, vga_font, vga_regs, port and string
  I/O) are now test modules of dos.rs, unchanged otherwise.
- tools/check_layers.py (CI): src/pc.rs and src/pc/ never name crate::dos,
  crate::bios, crate::host, Loaded or Dos. Still mixed: bios/console.rs (DOS
  console output) and dos/services.rs (BIOS and DOS dispatch). Next: Cargo
  workspace crates.

Cloud Linux, release: 1073 Rust tests pass, 2 ignored (the same tests as
before); 0 rustc warnings in the release build; x86_64-pc-windows-gnu
cargo check (release, tests, dine-library) clean; portable-path,
program-specific and layer checks pass. No program was run by hand.

# Source folders for the machine, BIOS, DOS and front ends — 24 November 2026

Tony asked again for the common machine code, the BIOS and Dine's DOS to be
separate libraries (the Linux boot reuses many dos_*.rs files that are not
DOS). He chose a staged split: folders first, then Machine/Firmware, then
Cargo crates. This first step moves 60 files with `git mv` and no code
change; module names stay, only `#[path]` and `include_str!` paths change:
- src/pc/: pic, pit, rtc, ports, string_io, speaker_wave, soundblaster, fdc,
  ata, vga, vga_regs, vga_font, keyboard, serial.
- src/bios/: disk (was dos_bios_disk), folder_disk, boot, block_move,
  planar, vectors, console, graphics_text, color_text, font8x8.txt,
  font8x16.txt.
- src/dos/: memory, services, files, lfn, nls, exec, break, ansi, xms,
  mouse, stoplog, history, live_diagnostics, encoding, text_io.
- src/host/: session, disk_set, console (was dos_host_console), keys,
  terminal, terminal_graphics, speaker, sb_audio, audio, select,
  media_dialog, media_launch, catalog, catalog_instance, setup, config,
  config_edit, own_programs, vga_text, guest_keymap.
- tools/export_runtime.py, ci_changes.py, verify_mandel_cga/vga.py and
  program_specific_allow.txt follow the new paths.
Files that still mix layers are listed in docs/development/DINE_ARCHITECTURE.md.

# svgalib 1.1 under MCC Linux 1.0: VGA modes through the registers — 24 November 2026

Tony's next step after gcc: svgalib. Era source: svgalib 1.1 (May 1994,
svgalib111.tar.gz from slackware-2.0.0/source/d/svgalib of
github.com/youngd24/oldlinux, SHA256 ea7b2157...df86, not in the repo),
built in the guest with gcc 2.5.8 (tools/mcc/svgabld.sh, svgalib.txt).
- svgalib's VGA driver sets modes by writing the misc output, sequencer,
  CRTC, graphics controller and attribute registers, no BIOS. In a booted
  machine (src/dos_vga_regs.rs) those registers now take any value; CPU
  access to A0000h follows the live sequencer/GC values (Ram's planar
  window or plain RAM, planes kept while unmapped for the font restore)
  and vga::Display is read from the registers (13h, 0Dh/0Eh/10h/12h, text
  with the CRTC's size; anything else is mode FFh, shown as nothing).
  Dine's DOS keeps its stricter rules.
- `shot FILE` script step: the graphics screen as a P6 PPM.
- FUCOMPP (DA E9), which svgalib's build (gcc's float code) needed.
- tools/mcc/ustar_repack.py, svgalib.txt, vgatest.txt, vgamand.txt;
  programs/linux/vgamand.c.

Local Linux (cloud), release: 1067 Rust tests pass, 2 ignored (5 new:
three register-level mode sets in tests/unit/dos_vga_regs.rs, FUCOMPP,
the shot step). In the guest: vgatest mode 5 (320x200x256: lines and the
grey/red/green/blue ramps) and mode 4 (640x480x16: all 16 colours) drawn
and back to text; vgamand 256 took 112 ticks (1.12 s), vgamand 16 622
ticks, sums 1104757 and 5294314 as the host's, and every screenshot pixel
has the colour of its iteration count. Mode X (vgatest 6-8), the 2-colour
modes and SVGA chipsets were not tried. The console window and Windows
were not run.

# gcc 2.5.8 and a timed Mandelbrot under MCC Linux 1.0 — 24 November 2026

Tony asked for comparison software: gcc and a Mandelbrot inside Linux, so
that PIL runs real 386 code from a 1994 compiler (Dine's DOS answers DOS
calls on the host). Then svgalib, later.
- `pil --boot-probe ... --script FILE` (dos::boot_script,
  boot_script_probe): run/type/prompt/screen/floppy/show/mark steps,
  output streamed; tools/mcc/install.txt, gcc.txt, mandel.txt.
- `pil-files --new-tar-floppy IMAGE [--size KB] FILE...` (dos::tar_floppy): one
  ustar archive on a diskette image, read in Linux with cpio. gcca.tgz
  (SHA256 caf7ac51...c7eb) and gccb.tgz (445e35d6...dffdf) from
  youngd24/oldlinux mcc-linux/MCC-1.0/packages, outside the repo.
- programs/linux/mandel.c: MANDEL.COM's picture in C; `i` fixed point
  (sum 15564, same characters as `pil --dos-text MANDEL.COM` on the
  host), `f` double (sum 15584, as the host build).
- Decode cache and blocks: their entries compared the whole SegmentState,
  so every page fault (CR2), CR3 load and task switch (TR) threw them away.
  SegmentState::same_code_context compares what decoding depends on (the
  six segment caches and selectors, MSW, mode, paging, flag checkpoint);
  code stamps still translate through the current CR3. Base install
  390 s -> 60 s host time.
- `--fpu 80387` for --boot-probe and booted consoles. AT error path: an
  unmasked 387 exception (zero divide, precision so far; others still
  stop) sets ES/B and the busy latch and raises IRQ13 (slave IRQ5); FWAIT
  and ESC wait (Outcome::Busy, interrupts taken) until OUT F0h clears the
  latch. Linux 1.0's check_fpu: "Ok, fpu using irq13 error reporting".
  FNSAVE/FRSTOR (DD /6, /4) and DC C0-FF (FADD..FDIV ST(i),ST) are new.

Local Linux (cloud), release: 1062 Rust tests pass, 2 ignored (6 new: the
decode cache across page faults and task switches, DC register forms, the
IRQ13 error and busy latch, FNSAVE/FRSTOR, script parsing and a scripted
boot sector, the tar diskette). From an empty 40 MB image with the three
scripts: install 95 s, gcc 80 s, mandel.txt 73 s host time (boot ~30 s
each). In the guest: `gcc -O2` 10.3 s (7.18 user); `mandel i 500` 760
ticks (7.6 s, about 400,000 instructions a picture, 24 million steps/s);
`mandel f 100` 1150 ticks with --fpu 80387; float x20 without it 141 s
(Linux's emulator). MANDEL.COM is 429,253 instructions a picture. The
console window and Windows were not run.
# A host folder as a disk for booted systems: --hd-folder — 24 November 2026

Tony asked for "virtual folder harddisk support", so that Linux under PIL
can see host files (Mandelbrot sources, later GCC). A booted system reads
sectors, so the folder becomes a real disk (src/dos_folder_disk.rs):
- `--hd-folder DIR` (`--dos-console --boot` and `--boot-probe`): an MBR
  with one FAT16 partition (type 04h, 65 cylinders = 32 MB, more when the
  folder needs it, type 06h then) holding the folder's files and
  subdirectories under 8.3 names (Dine's --mount names and BASIS~N
  aliases). It is a temporary image file behind the next fixed disk (81h
  /dev/hdb after a hard disk, else 80h). Limits: 8,000 entries, 511 in the
  top folder, 16 MB a file, 128 MB in all.
- When the run ends, new and changed files go back to the folder and new
  directories are made (new names lower case); nothing is deleted or
  renamed; a file that changed on the host during the run is not
  overwritten and is named. A volume that cannot be read back keeps its
  image and names it. Linux must `sync`/`umount` first.
- Fixed disk 81h: INT 13h (AH=15h 03h, AH=08h counts two), its parameter
  table at F000:E411 behind INT 46h, CMOS 12h low nibble Fh and 1Ah = 47,
  0040:0075 = 2, and the AT controller's primary slave with its own
  INITIALIZE DRIVE PARAMETERS geometry (one shared task file).
- `--boot-hd IMAGE --hd-image DISK` is now allowed (two fixed disks).

Local Linux (cloud), release: 1060 Rust tests pass, 2 ignored (5 new: 4 in
tests/unit/dos_folder_disk.rs: layout read back by containers::parse,
write-back with a host-side race and a deletion, an unreadable volume
keeping its image, limits; 1 in tests/unit/dos_ata.rs: the slave, INT 46h,
CMOS, INT 13h); 0 rustc warnings. MCC 1.0+ (nocdboot 9ae65a42..., root
0959510f...) through the probe: the kernel reports "hdb: hdb1"; installed
onto a scratch 40 MB hda1 (mkfs ext2, Base) and booted `ro root=301`: as
root, `mount -t msdos /dev/hdb1 /mnt`, `ls -l` listed the folder and a
subdirectory, `cat` read a file; `echo >`, `mkdir`, `cp` and `echo >>`
then `umount`; afterwards the folder held linux.txt, newdir/m2.c and the
appended hello.txt ("1 changed and 2 new files copied back, 1 new
directories"). The console window path was not driven. Not run on Windows.
# MCC 1.0 walkthrough, guest keymap for pastes, menu paste once — 24 November 2026

Tony installed MCC Interim 1.0+ on Windows and booted it to a root prompt,
but many steps were missing from docs/BOOT.md, the boot printed "harddisk
I/O error, dev 0305, sector 0 / Unable to find swap-space signature"
twice, and a paste from the window's right-click menu arrived twice with
`-` as `+` and `/` as `-` (Finnish keymap loaded in Linux).
- docs/BOOT.md: the whole install, step by step: download and gunzip
  (PowerShell and sh), the empty image, every installer question and its
  answer, booting from the hard disk with `ro root=301`.
- The swap lines: Tony answered `y` to the swap question, whose default is
  /dev/hda5; Linux 1.0 refuses a read past the end of a partition (here of
  size 0) before it reaches the controller, so a PC printed the same, twice
  because /etc/bcheckrc and /etc/rc both run `swapon -a`. Not a PIL bug;
  the walkthrough says to answer `n` and how to remove the line.
- The double paste: the right press that opened the host menu was seen
  again by the selection gesture in a move with the button still down,
  which pastes. Selecting::hold marks it as the menu's.
- src/dos_guest_keymap.rs: text typed as key presses on the guest's layout
  (us, uk, fi; Shift and AltGr around keys, a space after a dead accent,
  modifiers released before a paste). A paste into a booted machine uses
  it; Dine's DOS still gets BIOS words. `--guest-keymap us|uk|fi` for
  `pil --dos-console` and `pil --boot-probe` (whose `--type` uses it too),
  session command `guest-keymap NAME`.

Cloud Linux, release: 1056 Rust tests pass, 2 ignored (1 new keymap test;
the selection test gains the held right press); 0 rustc warnings in the
release build; portable-path and program-specific checks pass. Through the
probe on the installed 40 MB image, with /etc/kbmap set to fi-latin1 and
with the default UK map, a typed `echo` line with @ # | \ ~ $ ! { } [ ] ^
< > ; came out as written (--guest-keymap fi and uk). The swap question
with `y` shows the default /dev/hda5. The window and its menu paste were
not driven (no Windows here).

# MCC Interim 1.0+ (Linux 1.0.4) installs and boots — 23 November 2026

Tony chose MCC from github.com/youngd24/oldlinux (mcc-linux) before
Slackware, and svgalib before X. That repository holds one MCC release,
1.0+ (Linux 1.0.4, March-May 1994), with a boot and a root disk (1.2 MB),
13 base and 12 extra packages, and no svgalib or X server. Under PIL it met:
- 8042 commands ADh/AEh (Linux 1.0's keyboard interrupt disables the
  interface around its port 60h read): keys wait in the keyboard while off.
- Network-driver ISA probes: a word access to a port no device answers is
  an open bus (FFFFh) in a booted machine; the Sound Blaster addresses
  nothing decodes (220h-223h, 227h, 22Bh, 22Dh) read FFh, writes ignored.
- The boot disk's init asks for the root disk. Diskettes now change: the
  drive's change line (FDC 3F7h bit 7 until a seek or recalibrate, INT 13h
  AH=16h 06h once), `--boot-probe --change-floppy STEPS:IMAGE` and
  `--dos-console --boot IMAGE --floppy IMAGE2...` with Ctrl+Shift+F1/F2
  (Session::boot_diskettes). Same format only.
- With `--rtc-year 1994` (#305) Linux 1.0 writes the RTC through CMOS
  status A and B: SET (status B bit 7) now freezes the clock registers and
  stages writes until it clears; a write outside SET takes effect at once;
  status A's divider reset (DV 11xb) is accepted. Binary/12-hour modes and
  RTC interrupts still stop.

Local Linux (cloud), release: 1055 Rust tests pass, 2 ignored (after merging dev; 4 new in
tests/unit/dos_boot.rs: open-bus probes, ADh/AEh, the change line, the
console's disk change; 1 RTC SET unit test; the INSB stop test now uses
port 300h); 0 rustc
warnings. MCC 1.0+ nocdboot (SHA256 9ae65a42...b59048c) and root (SHA256
0959510f...a3f9f), gunzipped from the release, scripted through the probe
with a 40 MB image: `ramdisk`, root disk, "VFS: Disk change detected on
device 2/0", the menu; fdisk (hda1), mkfs ext2, install Base (CRC verified)
and the follow-up questions; then the boot disk with `ro root=301`: "This
is Linux 1.0", root login, `uname -a`, `df`, `ls /`, `free` answered;
with `--rtc-year 1994`, `date` gave today's date and time in 1994 (the
prompt read 23:59:59 without it). The console window path was not driven.
Not run on Windows.
# --rtc-year: a real-time clock in another year — 23 November 2026

Tony's MCC Interim shell showed 23:59:59 in its prompt. Linux 0.99 reads
only the last two digits of the CMOS year (26) and computes a time before
1970, as it would on a 2026 PC. Tony: "Yes, add it".
- `--rtc-year YEAR` (1980-2099) for `pil --dos-console` and
  `pil --boot-probe`, and the session command `rtc-year YEAR`: the RTC and
  DOS's date run in that year from today's month, day and time (29 February
  becomes 28 February in a common year). Rtc::date_in_year,
  Loaded::set_rtc_year; host_console::Options gains rtc_year.
- docs/BOOT.md: the option and the MCC install note; `pil --help` lists it
  with the --boot options.

Local Windows, release: 1052 Rust tests pass, 2 ignored (2 new: the RTC in
another year with the leap-day case, and CMOS year and century 1993 read
by a boot sector). MCC Interim from a copy of the installed 40 MB image,
`--boot-probe ... --rtc-year 1993`: the prompt shows the time and `date`
answers "Tue Nov 23 20:37:36 1993" (the probe runs on UTC). The console
window was not driven here.
# Review fixes for the MCC Interim work: console from the CRTC, TLB, FDC — 23 November 2026

Tony asked for a review of the Linux boot work (#294-#304) and said yes to
fixing what it found.
- Console layout (replaces the video BIOS copy of #303/#304; a real VGA
  BIOS keeps no such copy). In a booted machine the front ends now take
  the page start and cursor from the CRTC start (0Ch/0Dh) and cursor
  location (0Eh/0Fh) registers, the cursor shape from 0Ah/0Bh, and the
  mode, columns and rows from vga::Display, which only a BIOS mode set
  changes (the model refuses CRTC timing writes, so it keeps the mode they
  describe). A program writing the CRTC itself (cursor off through 0Ah)
  is shown; a write to 0040:004A changes nothing on screen, as on the
  hardware. Dine's own DOS reads the data area as before.
  `console::shown_mode` replaces `console::bios_video`; desktop_vga_raw
  uses it too.
- TLB (memory.rs): `store` and `write_bytes` without paging now flush the
  TLB on a write to a page-table frame it used. Before, a host-side write
  between runs (RAM in host view) left it stale. The misplaced doc comment
  and `#[inline]` are back on `set_paging`.
- Diskette controller: a READ/WRITE DATA without MT that ends at EOT
  reports C+1, H, R=1 (uPD765 result ID table; it reported C). MT on a
  one-sided track reports side 1 of the same cylinder. DMA master clear
  (0Dh) leaves the channel-2 page register, a separate latch on the AT.
- AT disk: an error loading the next sector of a multi-sector read now
  stops the run instead of being dropped (the next data read would have
  indexed past the sector buffer). The image file is opened once, at the
  first write, and kept open.

Cloud Linux, release: 1048 Rust tests pass, 2 ignored (3 new: a booted
screen following the CRTC registers and not 0040:004A, host writes to
page tables flushing the TLB, the FDC result ID without MT; 2 boot tests
and 1 FDC expectation updated); no rustc warnings in the release build;
program-specific and portable-path checks pass. MCC Interim, the console
window and Windows were not run here.

# The console cursor keeps its BIOS shape under Linux — 23 November 2026

Tony, after #303: MCC Interim ran from /dev/hda1 to a root shell in the
console window, with the cursor drawn at the top of its cell. The window
read the cursor shape from 0040:0060, which Linux 0.99's kernel overwrites;
it now reads the video BIOS's copy (console::bios_video, #303).

Local Windows, release: 1051 Rust tests pass, 2 ignored (1 new in
tests/unit/dos_boot.rs: the shape after a boot sector fills
0000:0400-04FF). The window itself was not driven here.

# The console window keeps the BIOS screen layout under Linux — 23 November 2026

Tony, after #302, booting MCC Interim from the hard disk in the console
window: Linux's messages ran down the screen one character per row. The
window took the text width from 0040:004A, and Linux 0.99 has its kernel at
physical 0, so once it runs that word is kernel code (1 column).
- src/dos_console.rs: in a booted machine the video BIOS keeps its own copy
  of its data at 0040:0049-0040:0085 after each INT 10h call (and at boot);
  `console::bios_video` gives the front ends that copy, elsewhere the data
  area itself. Dine's own DOS reads as before.
- The window and terminal (`grid`, the graphics-mode check and notes) and
  the session screen (columns, page, page size, cursor words, the mouse
  cell's mode) read through it.

Local Windows, release: 1050 Rust tests pass, 2 ignored (1 new in
tests/unit/dos_boot.rs: a boot sector prints, then fills 0000:0400-04FF;
the session screen still has 80 columns and the character); 0 rustc
warnings. The console window with MCC was not driven here.

# AT hard-disk controller: MCC Interim installs onto a hard disk — 23 November 2026

Tony chose the hard disk ("hd") over register-level VGA modes, so that MCC
Interim can install a full system (SVGAlib would come later). In a booted
machine with a fixed disk:
- src/dos_ata.rs: the WD1003/ATA-1 task file at 1F0h-1F7h and 3F6h with
  IRQ14 through the slave PIC (new Pair::raise_slave/slave_ready/
  slave_vector/acknowledge_slave; the loop delivers it after the diskette
  IRQ6). Recalibrate, read and write sectors (one IRQ per sector, the first
  write sector without one), verify, seek, diagnostics, initialize drive
  parameters (its geometry is used for CHS), identify (ATA-1 words, LBA
  supported, no multiple mode), power and set-features as no-ops, others
  aborted; CHS or LBA; SRST and nIEN. The absent slave reads 0 and takes no
  command. Without a booted fixed disk the ports stay an open bus.
- src/dos_bios_disk.rs: a fixed disk read from a file writes each changed
  sector back to it (INT 13h and the controller); diskettes stay in memory.
  INT 41h points at a 16-byte fixed disk parameter table at F000:E401;
  0040:0075 counts one fixed disk; CMOS 12h = F0h, 19h = 47.
- dos::boot_with_hard_disk; `--hd-image DISK` next to `--boot` (console)
  or a probe image; `--boot-hd`/`--hd` now write back to the file;
  `pil-files --new-hd-image FILE MB` makes an empty image (16 heads, 63 sectors,
  whole cylinders, refuses an existing file).
- Tony's first console run stopped on "BIOS screen size read: AccessFault
  ... page: Some(0)": the front ends read 0040:004A, B8000h and the like
  through the guest's page tables, and a Linux process leaves page 0
  unmapped. The run loop now leaves RAM in host view (Ram::host_access:
  physical addresses, TLB kept) when it returns and restores the CPU's
  paging when it starts, so screens and BIOS data are read as the display
  hardware reads them (the headless probe showed blanks there before).
- `--boot-probe --type STEPS:TEXT` (repeatable) types at a step count, with
  Shift for capitals and shifted symbols; typing waits for room in the
  keyboard queue (keys were dropped when it was full).

Local Windows, release: 1043 Rust tests pass, 2 ignored (7 new: 6 in
tests/unit/dos_ata.rs, the BIOS table and CMOS, reset and identify, a CHS
read across heads, an LBA write and errors, IRQ14 to a guest handler, the
port ownership, write-back to a temporary file; 1 typing test in
tests/unit/dos_boot.rs); 0 rustc warnings. MCC Interim (local) with a
40 MB image, scripted through the probe: "hda: bad partition table", then
fdisk (one primary partition, written; "hda: hda1"), mkfs (Minix, long
names), install Base (CRC verified, 1952 KB used) and a clean unmount;
booting again with `rw root=301` fsck'd and mounted /dev/hda1 as `/`, `7`
skipped the package disks, `root` logged in, and `ls /`, `df` and
/proc/meminfo answered. The console window path (`--dos-console --boot
... --hd-image`) uses the same functions but was not driven by hand. Not
run on Linux.

# Compiled blocks in protected mode and with paging (Linux plan milestone 5) — 23 November 2026

Tony: "yes" to milestone 5, to make the Linux boot fast. Protected-mode code
ran one instruction at a time, and under paging the decode cache refetched
every instruction byte by byte through the page walk.
- src/memory.rs: code stamps (decode cache and blocks) record the bus
  address the code was found at. With paging the code must lie in one page;
  each check translates the linear address again with the current CR3 and
  CPL (a TLB hit, or a walk that sets the accessed bits a fetch sets) and
  compares the frame before the 64-byte line counters. A remapped page, a
  page the CPL may not read, or a write to the code through any alias fails
  the check. src/cache.rs now stamps paged entries too.
- src/block_compiler/engine.rs: blocks are planned in protected mode and
  with paging; under paging a block stays in its first instruction's page;
  a 16-bit code segment still ends a block at IP FFFFh. Real and V86 mode
  keep the linear exclusions (Dine's low memory, video, ROM, above 1 MiB);
  other protected-mode code excludes video memory and the ROM/BIOS area by
  bus address. `run` sets the RAM's paging state first.
- Not done: the precompiled forms still enumerate the real-mode decoder; a
  32-bit instruction uses a native form when its PIL program matches one,
  else the interpreter inside the block.

Local Windows, release: 1036 Rust tests pass, 2 ignored (1 new in
tests/unit/precompiled.rs: an original boot sector entering paged 32-bit
protected mode, remapping a called page and rewriting its own code through
an alias page, blocks against the interpreter per slice plus the stored sum
checked against the round count; it fails with the remap check removed);
0 rustc warnings. MCC Interim to its menu (200 million steps): 80 s -> 11 s.
Doom v1.9 (DOS/4GW, Tony's files, local), 300 million steps through
`--dos-session`: 90 s -> 24 s, still running. Runs use the host clock, so
step-for-step comparisons of these workloads were not possible. test386
with blocks was not run. Not run on Linux.

# Linux 0.99.10 boots to MCC Interim's menu (Linux plan milestones 3-4) — 22 November 2026

Tony's goal from 21 November: boot early Linux, MCC Interim 0.99.p10+
(git-ignored images/mcc-interim/boot). `pil --boot-probe ... --keys "\r"`
now runs LILO, the kernel and MCC's install menu: "VFS: Mounted root (minix
filesystem) readonly", "Linux version 0.99.10 ... Jul 7 1993", the menu
(fdisk, swap, mkfs, install, /bin/sh, quit) waiting at "?". What it took:
- Keyboard commands through port 60h (ACK FAh, reset FAh AAh, echo,
  identify, FEh otherwise); the reply fills an empty output buffer, IRQ1
  announces it when a guest owns IRQ1; a polling read of port 64h with
  IRQ1 not deliverable takes the next code in.
- COM2-COM4 (and COM1 without a session) are an open bus; 3BCh-3BEh like
  the other printer ports; in a booted machine any port no known device
  answers is an open bus (SCSI, Ethernet and other ISA probes).
- src/dos_fdc.rs: the diskette controller with DMA channel 2 and IRQ6
  (booted machine only), through a general master-PIC IRQ helper; IRQ
  2-7 vectors at a bare IRET when booted. DMA works on physical addresses
  (Ram::physical).
- A 256-entry TLB for the page walk (flushed on a directory change, paging
  off, or a CPU write into a cached page-table frame): 100 million Linux
  steps 194 s -> 51 s.
- The boot probe reads the screen from the CRTC start address (the Linux
  console scrolls that way), as the session screen already did.

Local Windows, release: 1035 Rust tests pass, 2 ignored (4 FDC, 1 TLB, 1
keyboard-command test; the echo test now queues the second reply); 0 rustc
warnings; portable-path and program-specific checks pass. MCC to its menu:
about 1.5 billion steps, 10.5 minutes headless (protected-mode code runs
in the interpreter, with no blocks; milestone 5). Printer ports still read
80h, so Linux reports lp0-lp2 and PLIP on them. The menu itself was not
driven further (no key after the LILO prompt). Not run on Linux.

# Booting disk images through the BIOS (Linux plan milestone 2) — 22 November 2026

Tony's goal: early Linux, MCC Interim 0.99.p10+ (one 1.2 MB boot floppy,
git-ignored images/mcc-interim/boot). Dine can now start the PC from a disk
image without its own DOS (docs/BOOT.md):
- src/dos_bios_disk.rs: images as BIOS drives 00h/01h/80h (floppy geometry
  by size; fixed disks 16 heads, 63 sectors). INT 13h 00h-04h, 08h, 15h-18h,
  no-op 0Ch/0Dh/10h/11h/14h, others AH=01h; status at 0040:0041/0074; the
  64 KiB DMA limit on diskettes (09h); diskette parameter table at
  F000:EFC7 (INT 1Eh, written as ROM contents); CMOS 10h diskette types.
- src/dos_boot.rs: dos::boot (XMS/UMBs off, Dine's DOS data cleared from
  0500h-9FFFFh, BIOS vectors only, exceptions and IRQ 8-15 at a bare IRET,
  DOS vectors 0, equipment word, all RAM fetchable, boot sector at
  0000:7C00 with DL=drive), INT 19h, and a headless probe. Loaded gains
  `disks` and `booted`; when booted a zero vector is a real 0000:0000 and
  the INT 23h/XMS/mouse return traps are off (Linux runs code at physical 0).
- `pil --dos-console --boot IMAGE` / `--boot-hd IMAGE`; `pil --boot-probe
  IMAGE [--hd] [--steps N] [--keys TEXT] [--keys-after N]`.
- INT 16h AH=03h (typematic rate) is accepted with no effect (Linux setup
  calls it). Port 80h writes are traced only in ROM mode (an OS uses the
  port as an I/O delay).

Local Windows, release: 1030 Rust tests pass, 2 ignored (4 new in
tests/unit/dos_boot.rs: an original boot sector reading sector 2 through
INT 13h and printing through INT 10h, the DMA-page refusal, AH=08h and CMOS
for a 1.2M image, image sizes); 0 rustc warnings; portable-path and
program-specific checks pass. MCC Interim (local, not in the repo): LILO
shows its `boot:` prompt; with Enter it prints "Loading read-only....", the
kernel switches to protected mode, uncompresses and prints "Console:
colour", then stops on OUT 60h (a keyboard command, milestone 3), 5.5 s.
FreeDOS kernel boot not tried. Not run on Linux.

# DOS state apart from the machine (Linux boot plan, milestone 1) — 21 November 2026

Tony: "Boot early linux and implement the compiled protected code. First
modularize OS layer to have common functionality available for linux
also." Plan: docs/history/plans/LINUX_BOOT_PLAN.md (separate PR). A booted
kernel uses no DOS, so the DOS run by Dine has to be a layer over the PC,
not part of it.
- dos::Loaded keeps the machine: CPU, RAM, segment state, FPU, devices
  (speaker/PIT/PIC, Sound Blaster, CMOS/RTC, VGA, COM1), BIOS tick count,
  decode cache, blocks and diagnostics. New dos::Dos (field `dos`) holds the
  33 DOS fields: MCB arena and allocation strategy, loaded-program layout,
  PSP, DTA, handles and drives, EXEC frames, console line state, break and
  verify settings, country, the INT 23h frames, the INT 33h mouse driver
  and XMS.
- 725 uses changed from `p.x` to `p.dos.x`, found by the compiler (no text
  search). No behaviour change; the device modules already used only
  machine fields.
- Not done here: the firmware interface for INT n. It comes with the BIOS
  boot path (milestone 2), its first user. Device files keep their
  dos_*.rs names for now, to keep merges with open branches small.

Local Windows, release: 1023 Rust tests pass, 2 ignored; 0 rustc warnings
(release and dine-library); portable-path and program-specific checks
pass. TPC 7.0 compiling the 2,256-line test program: 8,770,681 steps and
0.88 s, as before. Not run on Linux.

---

Older entries (October–21 November 2026) are archived in
[docs/history/STATUS_2026-10_to_2026-11-21.md](../history/STATUS_2026-10_to_2026-11-21.md).
