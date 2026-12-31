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
- OPL2 (AdLib) FM synthesis with unified SB/OPL2 mixing, SB 2.01 high-speed DMA (`90h`/`91h`), `E7h` ESS probe ignored, and PIT channel 0 binary mode 0 (`30h`).
- VGA modes `00h`/`01h` desktop scanout, mode `07h` (`B0000h`/CRTC `3B4h`), mode `11h` (640×480 2-colour), `INT 10h` DAC paging (`1013h`/`101Ah`), grey-scale summing (`101Bh`), `BL`-indexed `1010h`/`1015h`, and CRTC panning / `LINE_COMPARE` split-screen.
- `--mhz MHz|max` CPU speed throttle, `pil --debug-service --dos`, and unclaimed `INT 2Fh` installation checks (`FB42h` `BX=0014h`/`1001h`, `4000h`/`4010h`).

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
- `pil --new-tar-floppy IMAGE [--size KB] FILE...` (dos::tar_floppy): one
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
  `pil --new-hd-image FILE MB` makes an empty image (16 heads, 63 sectors,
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
also." Plan: docs/development/LINUX_BOOT_PLAN.md (separate PR). A booted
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
# STATUS.md merges like CLAUDE.md — 21 November 2026

Tony: open PRs kept conflicting after merges even though the update-prs
workflow should fix them. Every PR adds its note at the top of both
CLAUDE.md and docs/development/STATUS.md; only CLAUDE.md had the union
merge driver, so STATUS.md conflicted, and the workflow (which regenerates
docs/SHA256SUMS only when that is the sole other conflict) rightly left
those branches alone. .gitattributes and update-prs.yml now give
docs/development/STATUS.md the union driver too.

# Blocks per segment state; REP elements in batches — 21 November 2026

Tony asked to speed up REP after the native Turbo Pascal benchmark (TPC
7.0 compiling a 2,256-line program: 14.7 s on Dine, 2.0 s native). Profile
spans showed REP was not the main cost: 11.4 of 14.5 s went to planning
blocks, 678,000 plans for 8.8 million steps. The block map kept one block
per linear address with an exact segment-state guard, and a routine
entered with DS or ES alternating between values (656,100 of the misses)
threw its block away on every entry.
- src/block_compiler/engine.rs: up to four blocks per linear address
  (VARIANTS), most recently planned first. A block whose code changed is
  replaced in its slot; with no free variant the least recently planned
  one gives way. The guard (segment state, window, code bytes) is the same.
- src/dos.rs: after a REP element runs and the instruction is still
  repeating, the following elements run in the same pass of the DOS loop,
  up to the next 256-step timer poll and the budget (so interrupts and host
  events are seen at the same step counts), with no interrupt shadow, not
  in ROM mode and not while history or the text watch is on. A fault ends
  the batch where it occurred, as before.

Local Windows, release: 1023 Rust tests pass, 2 ignored (1 new, in
tests/unit/precompiled.rs: REP MOVSW and a subroutine entered with two DS
values, blocks against the interpreter per slice, and one-step slices,
which never batch, against one run: same CPU, RAM and counts). TPC 7.0 on
Dine, same program, 8,770,681 steps either way: 14.7 s -> 0.98 s with the
variants, 0.87 s with REP batching too (3 runs each). Native_TPC.exe
(tools/bench_native_application.py, 3 runs) stays at 1.90 s: native
applications run through their own prepared dispatcher, not the shared
blocks, so the original on Dine is now about twice as fast as the native
application. Making the prepared path chain like blocks is open. Host independent:
no architecture conditionals, unsafe or intrinsics. Not run on Linux.

# Native applications find their support files — 21 November 2026

Tony asked to fix Turbo Pascal's support files in the native (compiled)
version and to benchmark it against the original. Native_TPC.exe (his
native-batch build, local only) printed "Warning: TURBO.TPL not found" and
"File not found (H.PAS)" when the launch folder held both. The launch folder
was C:, but a pildos.conf with its own C= (found through the executable's
parent folders) replaced it with the image, and the program's own path in
its environment was C:\TPC.EXE, the launch folder, never where its files lie.
- dos::place_host_program (dine_ffi::prepare, so native applications and
  Dine_<program> launchers): the launch folder is the current drive and
  directory, through a configured host drive that contains it (cd'ed into),
  else on a free letter, so every configured drive stays (the #289 test
  now checks the configured C: and a launch-folder name). The environment's program path
  names the host executable's folder, through a configured drive that
  contains it (8.3 aliases for long names, as DOS lists them), else that
  folder mounted on a free letter (E: down to A:).
- Drives::host_location/select_directory/dos_directory/free_letter;
  dos::set_program_path rewrites the environment block in place.
- tools/bench_native_application.py: original on `pil --dos-session` and
  the native application with DINE_PROTOCOL=1, same files and command line
  in a fresh folder, same `run 1000000 buffered` loop to the exit, empty
  configuration; median run-loop time and instruction counts.
- docs/NATIVE_APPLICATIONS.md: keep a native application beside its
  original's support files (compile with --output-dir into that folder).

Local Windows, release: 1022 Rust tests pass, 2 ignored (1 new, with
temporary folders: a configured C: no longer hides the launch folder; a nested long-named folder
on D: gives D:\LANG\LONG-F~1\TOOL.COM). Native_TPC.exe with TURBO.TPL beside
it, started from another folder under Tony's pildos.conf: compiles H.PAS
there. Benchmark, TPC 7.0 compiling a generated 2,256-line program (250
functions, 45,808 bytes code), 3 alternating runs: both 8,770,681 guest
instructions, exit code 0; original 14.72 s median, native 1.96 s (7.5x).
Both are slow per instruction: about 165,000 of the hot steps are REP MOVSW
elements (F3 A5), each one DOS-loop iteration (about 1.5 us; the original
with PIL_PRECOMPILED=off takes 13.8 s, so the blocks are not the cost).
REP batching is not done here. Not run on Linux.
# Writes the 386 makes before #SS/#GP (SingleStepTests/80386 run 11) — 20 November 2026

Tony: "next todo". The protected-mode plan's ten increments are merged, so
this takes the real-mode SingleStepTests/80386 leftovers (Tony's standing
priority). Of run 07's 130 real failures, 115 were writes the 386 makes
before an #SS or #GP; PIL made none. All are now modelled:
- REPE/REPNE CMPS/SCAS: a fault in a later element keeps the flags of the
  elements already compared (the 386 pushes them in the #GP frame). PIL
  restored the entry EFLAGS, which the current Intel SDM describes for later
  CPUs. The flag checkpoint stays (traces, block boundaries) but no longer
  restores anything.
- New PIL token `effects_before_fault` (first operation): when a `load`,
  `load_segment`, `store` or `store_segment` fails its segment or RAM check,
  the stores staged so far and the earlier `write_gpr` effects are made, in
  token order, before the fault. Interpreter and emitter share the rule;
  without the token nothing changes.
- PUSHA/PUSHAD stage their slots from DI (lowest address) upwards; POPA/
  POPAD write each register as its slot is read; ENTER keeps its pushes
  before a copied frame pointer whose read faults. A slot crossing the end
  of a 16-bit stack (or the SS limit) leaves the earlier slots/registers
  changed and SP/ESP, BP unchanged.
- check_write_segment (ENTER's final SP check) is not covered: no case
  needed it and the 386's order there is not known.

Local Linux, release: 1011 Rust tests pass, 2 ignored (2 new in
tests/unit/stack.rs, the REP compare fault test now expects the kept
flags); generated-backend suite 282 cases (2 new: pusha_crossing_fault,
popa_crossing_fault); forms.rs regenerated (`--check` current).
SingleStepTests/80386 run 11 (local, all 941 files): 1,621,459 of
1,758,700 pass (run 10: 1,621,228, plus 62 from the later shift rerun),
0 generated-backend disagreements in 2,379 programs. Real failures 130 -> 15:
9 byte IDIVs (386EX AL=80h instead of #DE) and 6 port reads (IN from 1Fh
and 21h on the 386EX). Not run on Windows; no DOS program was rerun.

# One library implementation for PIL and Dine — 20 November 2026

The standard pil executable now calls dine::run_cli() through the Rust
library. The implementation moved from src/main.rs to src/lib.rs; main.rs
is a three-line caller. Cargo emits rlib and cdylib from the same library
target. Unit tests belong to the library and run once. The dine-library
feature still exposes the C ABI for existing Dine launchers. The executable
links the Rust library directly and needs no separate runtime DLL.

Removed the unused thiserror dependency and its now-unused transitive
packages from Cargo.lock. The separate target roots eliminate Cargo's
multiple-target warning, and removal of thiserror eliminates nightly's
unused-dependency warning. No warnings are suppressed.

Local Windows: nightly release build and nightly C ABI library build pass
without warnings. Nightly library tests: 1011 pass, 2 ignored (the existing
unused-mut warning in an FPU test remains). CLI selftest, Dine C ABI and
redirected text I/O integration checks pass; runtime export (2), runtime
startup (5) and launcher (24) Python tests pass. The stable cargo check and
portable-path/program-independent checks also pass. Linux CI is pending.

# Dr.Web 3.23 reaches its menu: DOS verify flag, INT 13h tracing — 20 November 2026

Tony's Dr.Web 3.23 (retro image, Utilities > Dr.Web scanner, a 1990s
Russian anti-virus scanner) stopped on INT 21h AH=54h. Run here through
FreeCOM from FD14LITE.img (copied from his driveD, not in the repo), it met:
- INT 21h AH=54h (get VERIFY): AH=2Eh sets the flag from AL (nonzero is
  on), AH=54h returns it in AL; off at start (FreeDOS inthndlr.c).
- INT 10h AX=1103h (character map select): BL goes to sequencer register
  03h in text modes, where programs may now write that register too.
  Glyphs stay the host font's, as with AX=1100h.
- INT 21h AH=BAh, one of the probes virus scanners make for resident
  viruses. Functions DOS does not define (18h, 1Dh, 1Eh, 20h, 6Bh and
  6Dh-FFh without an arm of their own) return AL=00h and change nothing
  else, as MS-DOS and FreeDOS do; this replaces the AH=DCh special case.
- An endless loop: Dr.Web traces INT 13h with its own small x86 emulator,
  which follows INT n through the vector. Dine's entries were INT n; IRET
  at F000:F000+3n, so INT 13h's vector led to INT 13h again. Entries are
  now a private HLT, n, IRET, caught by address before decoding (as DOSBox
  catches its callback opcodes); a tracer sees an ordinary instruction and
  runs it, and Dine answers the call there.
- INT 13h AH=54h, the harmless function it traces with: functions the AT
  disk BIOS does not define (06h, 07h, 0Eh, 0Fh, 12h, 13h, 19h and up,
  including EDD's 41h) give CF=1, AH=01h, with status 01h at 0040:0041
  (diskette) or 0040:0074 (fixed disk), as the IBM AT BIOS does. Defined
  functions Dine does not model (reads, writes) still stop.
After that Dr.Web finishes its memory scan ("no viruses found in memory")
and waits at its menu. Its text is code page 866; Dine draws CP437, so
the Russian text shows as other symbols (a CP866 font is not done).

Local Windows, release: 1011 Rust tests pass, 2 ignored (4 new; the
unsupported-DOS-call example moved from AH=E0h to AH=5Ch, and the entry
bytes test expects F4h n CFh). FreeCOM LH MEM, SuperCalc 5.5 (grid after
Enter) and Doom (60 s, startup) run as before. Single-step traps (TF) are
still not modelled; Dr.Web did not need them here. Not run on Linux.

# Upper memory (DOS=UMB) and LOADHIGH — 20 November 2026

Tony: "Can we load high then?" With the XMS driver installed, Dine now
acts as DOS=UMB (src/dos_memory.rs):
- C800-EFFF (160 KiB) is RAM; C000-C7FF (video BIOS) and F000-FFFF stay
  ROM. Conventional memory ends at 9FFFh, where a system MCB (owner 0008h,
  name "SC") spans A000-C7FF to the first upper MCB at C800h. It is 'Z'
  while the UMBs are unlinked and 'M' once AX=5803h BX=1 links them; list
  of lists byte 63h is the link state, word 66h holds 9FFFh. AX=5802h
  reports it.
- AH48 (and EXEC's choice of block) use upper memory only while linked:
  strategy 40h-42h upper only, 80h-82h upper first then conventional,
  00h-02h the whole chain in address order (FreeDOS DosMemAlloc).
- Upper memory is a code range (image.system slot 4): FreeCOM's LH moves
  part of FreeCOM into an upper block and runs it there.
- XMS 10h finds no UMB left (DOS holds them all: BL=B1h, DX=0); 11h/12h
  are BL=B2h. The case-map routine and the XMS entry moved to DOSDATA:03C0
  and 03D0 (the old places overlapped list-of-lists offsets 53h-66h).
- PIL_XMS=off or select_xms(false) removes the UMBs too (FFh bus again,
  conventional memory to A000h).

Local Windows, release: 1007 Rust tests pass, 2 ignored (3 new UMB tests;
4 older ones updated for the 9FFFh end, the 5803h link and the chain with
the system MCB; the arena tests use conventional memory alone); 0 rustc
warnings. FD14LITE.img (SHA256 f539d456...) FreeCOM, local:
- `MEM`: Upper 160K free; largest free upper memory block 160K.
- `LH MEM /C`: Upper 54K used while it runs, exit code 0.
- A 35-byte COM printing its CS (scratch, not in the repo): 1092h
  normally, C807h through `LH`.
SuperCalc 5.5 still reaches its grid. Not tried: DEVICEHIGH (Dine has no
CONFIG.SYS), LH of a TSR, JEMM386, MEM with PIL_XMS=off beyond one run.

# XMS 3.0 driver (protected-mode plan, increment 10) — 19 November 2026

Tony asked to continue the protected-mode plan; increment 10 was the XMS
driver. New src/dos_xms.rs, as DEVICE=HIMEM.SYS would load it:
- INT 2Fh AX=4300h returns AL=80h; AX=4310h returns ES:BX=0070:03D0 (0079h before the UMB change). The
  entry is RAM in Dine's DOS data segment (JMP SHORT +3, three NOPs, a
  private HLT the runner catches, RETF), so a program can hook it by
  patching a far JMP over the first five bytes and chain to entry+5.
- Functions 00h-0Fh and 88h, 89h, 8Eh, 8Fh of XMS 3.0: version 3.00 with
  an HMA; HMA request/release; A20 global/local (through the same gate as
  INT 15h AH=24h and the 8042); free-memory query; allocate, free, lock
  (DX:BX linear address), unlock, handle information, reallocate (in place
  when it can, else moved with its contents); move (0Bh) between handles
  and segment:offset memory with A20 on for the copy.
- Where XMS 3.0 leaves room, FreeDOS HIMEMX 3.34 decided (its source on
  Tony's retro image was read for behaviour, nothing copied): 48 handles;
  EMBs from 1 MiB + 64 KiB to 16 MiB (15,296 KiB), first fit; odd move
  length, or a range past the block or past 10FFF0h, A7h; forward overlap
  A8h; INT 15h AH=88h reports 0 KiB while the driver is installed (E801h,
  CMOS and AH=87h unchanged). UMBs: see the 20 November entry above.
  Unknown functions are AX=0, BL=80h. A call from V86 mode stops the run (not modelled).
- The driver is installed by default; PIL_XMS=off starts without it (old
  behaviour: AX=4300h unchanged, AH=88h 15 MiB). Loaded::select_xms for
  front ends; no pildos.conf key yet.

Local Windows, release: 1004 Rust tests pass, 2 ignored (9 new in
tests/unit/dos_xms.rs; 3 older tests now remove the driver for their
no-XMS expectations). Tony's local programs through tools/dos_terminal.py
(not in the repo), with a temporary call trace that is not committed:
- SuperCalc 5.5 (retro image, APP\SC5): with XMS it asks the version,
  takes the HMA and enables A20, then runs partly at FFFF:025E; Enter at
  its title opens the spreadsheet grid, as with PIL_XMS=off.
- Doom v1.9 (dosbench DOOMS, DOS/4GW, -warp 1 1 -nosound -nomusic, 60 s):
  queries 15,296 KiB, allocates it as one block and locks it at 110000h,
  then reaches R_Init as without XMS ("DPMI memory" 64 KiB lower). Not run
  further; no frames compared. CWSDPMI/Quake was not run.

# Doom past INT 33h 53C1h (Logitech SWIFT check) — 16 November 2026

Tony's Doom from the retro image (Games > Doom, Ultimate Doom v1.9,
DOS/4GW) stopped on "INT 33h mouse AX=53c1h is not implemented" once the
mouse driver was on (the earlier Doom runs had no mouse). 53C1h is the
Logitech SWIFT "get static device data" call that Doom's CyberMan startup
makes; a program expects AX=0001h when the driver has SWIFT. Dine's driver
(like CuteMouse) has no SWIFT, so 53C0h-53C3h now leave every register and
the ES:DX buffer unchanged, as a driver without the extension does. Other
unknown functions still stop.

Local Linux, release: 903 Rust tests pass, 2 ignored (1 new).
Doom (Tony's files, local only; DOOM.EXE SHA256 4970b0d1...05b38d4) with
the mouse on prints "Mouse: detected", "CyberMan: Wrong mouse driver - no
SWIFT", then plays its demos: 800 million guest steps, 536 distinct mode
13h frames, no service stop. No input was sent and no sound card was
tried. Not run on Windows.
# PIL Retro shortcut: catalog lookup and named errors — 16 November 2026

Tony's "PIL Retro" shortcut said "The runtime or catalog is missing": his
catalog.tsv (his own file, nothing in the repo writes it) sat in
images\retro\img, beside the extracted image, while PILmedia.vbs read only
images\retro\catalog.tsv. PILmedia.vbs now takes PIL_RETRO_CATALOG, else
images\retro\catalog.tsv, else catalog.tsv one folder below images\retro,
and names what is missing: the runtime, images\FD14LITE.img or the catalog
(with the places it looked). `pil --dos-catalog` reports the catalog path
and the line of a bad entry, accepts CRLF, a BOM and a missing sixth
(reserved) field, and checks the file before the one-browser lock. The
catalog format is now in docs/DOS_INSTALL_MEDIA.md.

Local Linux, release: the catalog tests pass (1 new). PILmedia.vbs was not
run (no Windows here).
# pil --dos-console says how the program ended; SPEAKER.BAS — 16 November 2026

Tony ran GW-BASIC with `--args T.BAS` (T.BAS was only on the cloud test
drive, not his D:) and got nothing: GW-BASIC printed "File not found" and
returned to DOS, the window closed, and dos_text_io printed nothing for exit
code 0. host_console::run now returns the program's last four screen lines
with text plus "DOS program ended: exit code N" (or the stop reason) after an
exit or stop, and `--dos-console` prints that in window and --tty
mode (stdout, so `> file` keeps it). A user quit prints only its line. The setup screen and catalog
(run_on) are unchanged: their start page already shows the result.
- programs/dos/SPEAKER.BAS (CRLF, as CUBE2.BAS): BEEP, SOUND 440,9, PLAY
  "MF T120 O3 L4 C D E F G", a SOUND sweep 200-2000 Hz, each named on the
  screen, then SYSTEM. versions.sha256 lists it, so own_programs copies it
  to D:.

Local Linux, release: Rust tests pass (1 new). Tony's GW-BASIC (local only)
in `pil --dos-console --tty` with a recording stand-in aplay: NOPE.BAS
prints "File not found" and "DOS program ended: exit code 0" after the
screen closes; SPEAKER.BAS gave 800 Hz, 440 Hz, 520/590/660/700/780 Hz and a
rising sweep, then its four last lines and the exit line. Tony on Windows
(his T.BAS, before this change): BEEP, SOUND and PLAY C D E played.
- Tony's `--args "/k mandvga" driveD\TIMEIT.COM` also flashed and ended:
  TIMEIT runs its command through COMSPEC, and a program started directly
  has no shell ("TIMEIT: cannot run COMSPEC, DOS error 2", exit code 1, now
  shown). Through FreeCOM it works: `--args "/C D:\TIMEIT /K D:\MANDVGA
  >D:\TIMING.TXT" images/FD14LITE.img::COMMAND.COM` wrote the timing to
  D:\TIMING.TXT here (local tty run, 5.4 s with terminal graphics).
- Tony (PR comment): own programs belong in a subdirectory on PATH, without
  sources. dos_own_programs.rs now copies only COM, EXE, BAT and BAS files
  from programs/dos to `PIL` on the own_programs drive (D:\PIL, created when
  missing, an existing folder in any case reused), with the same
  replace-only-our-versions rule; copies of ours that earlier starts left
  in the drive's root (programs and sources, any listed version) are
  removed, the user's own files stay. dos_config::apply sets PATH=D:\PIL
  (that drive's letter) in the first program's environment whenever that
  drive is mounted (also with a legacy --mount; dos::set_environment_path
  rewrites the block in place). Local: FreeCOM from FD14LITE.img with
  `/C TIMEIT /K MANDVGA >D:\TIMING.TXT` from C: found both through PATH;
  old root TIMEIT.COM and mandel.asm were removed, OWN.TXT kept.

# Speedsys 4.78 reaches its main screen — 16 November 2026

Tony's dosbench option n (Speedsys 4.78, local only, SHA256 84b9c04d...)
stopped on OUT 64h,FFh. Run here (copied from his driveD, not in the
repo), it met these stops in turn:
- 8042 commands F0h-FFh pulse output-port lines (bits 3-0 clear) for ~6 us.
  Odd values (FFh pulses nothing) change nothing; even ones pulse CPU
  reset and still stop.
- INT 1Ah AH=B1h (PCI BIOS): CF=1, AH=86h, no 'PCI ' in EDX (ISA AT).
- Its 4 MB REP MOVSD above 1 MiB in unreal mode faulted: AH=35h, 2Fh,
  34h/52h, INT 10h AX=1130h and INT 33h returned ES (and the mouse
  callback DS) with a fresh real-mode cache. They now change only the base
  (SegmentCache::real_mode_reload), as a real-mode MOV ES does on a 386.
- No ATA controller: ports 1F0h-1F7h, 170h-177h, 1E8h-1EFh, 168h-16Fh,
  3F6h, 376h, 3EEh, 36Eh read FFh/FFFFh and ignore writes; OUT EDh (delay)
  is ignored. 200h-207h (no game adapter) all read FFh.
- INT 1Ah AH=03h/05h set the session RTC time/date (BCD checked; DL=1
  daylight saving stops); DOS's clock and the tick count stay.
- ISA Plug and Play: writes to A79h go nowhere; register 00h through 279h
  places the read-data port ((value<<2)|3), which reads FFh (no cards).
- ROM writes: C0000h-FFFFFh is now ROM in Memory (Ram::rom): stores and
  write_bytes are accepted and leave its bytes, as on an AT (was a fault).
  Ram::protect (debugger/test read-only faults) is unchanged.
After that Speedsys draws its 640x480 screen (80386DX, 16 MB, about
900 MB/s here, NPU: No) and keeps running its tests: no stop in 3 billion
guest instructions, but the screen did not get further in that time.
Also: needs_extraction in dos_media_launch.rs is cfg(any(windows,test))
(Linux release warned since #228).

Local Linux, release: 907 Rust tests pass, 2 ignored (4 new tests, 1 new
RTC unit test; 5 tests that expected a ROM write fault updated); 0 rustc
warnings. Not run on Windows; Speedsys was run only via --dos-session.
# INT 15h block move and E801h (protected-mode plan, increment 9) — 16 November 2026

Tony asked for the next step of the protected-mode plan: the rest of
increment 9 (Dine memory above 1 MiB). New src/dos_block_move.rs:
- INT 15h AX=E801h returns AX=CX=3C00h (15 MiB between 1 and 16 MiB) and
  BX=DX=0 (nothing above 16 MiB), CF=0: the same RAM as AH=88h and CMOS.
  E820h and the rest of AH=E8h stay unsupported (CF=1, AH=86h).
- INT 15h AH=87h (block move) is a host-side copy of CX words between the
  source descriptor (ES:SI+10h) and the destination descriptor (+18h),
  forward word by word as the BIOS's REP MOVSW, so overlapping ranges
  give the same result. Success is AH=00h, CF=0, ZF=1. CF=1, AH=02h,
  with nothing written, for a descriptor the BIOS's protected-mode copy
  would fault on: not present, a system descriptor, a code or read-only
  destination, an execute-only source, expand-down data, or a limit below
  2*CX-1 (limit bits 19-16, G and base bits 31-24 are honoured).
- Choices: the A20 gate is left as the caller had it (SeaBIOS and DOSBox
  do so; the IBM AT BIOS leaves it disabled). More than 8000h words, a
  call outside real mode and an address past the 16 MiB of RAM stop the
  run with a message, as other unmodelled cases do. Words written to ROM
  (C0000h-FFFFFh) are dropped, as a CPU store there is.
- Increment 10 (XMS, INT 2Fh 4300h/4310h) is next and not started.

Local Linux, release: 986 Rust tests pass, 2 ignored (5 new; the E801h
"unsupported" check now tests E820h); `pil --selftest` passes. No guest
program that uses AH=87h or E801h was run (none at hand), and nothing was
compared with DOSBox-X or a real BIOS. Not run on Windows.

# PC speaker tones and BEL beeps in pil --pildos / --dos-console — 16 November 2026

Tony asked about Sound Blaster; real speaker tones came first, and GW-BASIC's
BEEP, SOUND and PLAY had to work.
- GW-BASIC stopped on its first sound: it writes a new PIT channel 0 count
  without a control word (music timer). dos_pit.rs Counter0 now takes a
  live count and loads it when the current period ends (the 8254 does so
  at the half-cycle in mode 3; here the whole period, so edge totals stay
  whole). Before, only rewriting the same count was accepted.
- The speaker signal, port 61h bit 1 AND channel 2 OUT (gate bit 0; mode 3
  square, mode 2 one-clock pulse, mode 0 low until terminal count, high
  with the gate low), is recorded with its PIT clock on each OUT to 42h,
  43h (channel 2) and 61h (dos_ports.rs Speaker::take_sound, at most 4096
  waiting). BEL in DOS output, INT 29h and BIOS teletype records a BIOS
  beep (896 Hz, 31/64 s, IBM AT BIOS values; queued, 2 s at most).
- src/dos_speaker_wave.rs synthesises 22,050 Hz PCM: box-filter average
  per sample, 20 Hz high-pass (a lone switch-on is a click), a sound under
  1 ms after 10 ms of silence held to 1 ms so microsecond ticks are heard.
  src/dos_host_speaker.rs runs it on an audio thread 50 ms behind the
  guest; src/dos_host_audio.rs streams to winmm waveOut (Windows) or
  `aplay`, else `pacat` (Linux/Termux). Opens at the first sound, closes
  after 1 s of silence; at exit up to 1 s more plays out. speaker_volume 0
  starts nothing. Replaces the fixed click of #207; the Tk terminal and the
  session protocol (beeps, tone) are unchanged.
- Sound Blaster/AdLib next would need: DSP reset/version at 22xh, 8-bit
  single-cycle DMA on channel 1 (8237 page/address/count ports, now
  ignored writes) with IRQ 5/7 through the PIC, a mixer, and an OPL2 FM
  model at 388h; streaming through the same audio thread.

Local Linux, release: 900 Rust tests pass, 2 ignored (7 new, the 2
click tests removed). GW-BASIC
(Tony's copy, local only) in `pil --dos-console --tty` with a stand-in
aplay that saved the samples: BEEP 800 Hz 0.25 s, SOUND 440,9 0.5 s, PLAY
"T120 O3 C D E" 523/587/659 Hz, 0.5 s each; PRINT CHR$(7) is GW-BASIC's own
800 Hz beep. x86_64-pc-windows-gnu cargo check (release, dine-library,
tests) clean; nothing was heard here (no audio device), not run on Windows.

# Tony's local media and FPU work merged up — 15 November 2026

Tony's uncommitted checkout (branch local/media-fpu-2026-11-15) brought to
a PR, as #126 did: install media catalog and disk sets (PILmedia, PILimages,
PILbuild, InstallRetroShortcut.vbs, src/dos_catalog*.rs, dos_disk_set.rs,
dos_media_*.rs, docs/DOS_INSTALL_MEDIA.md), FPU FTST, FXTRACT (normal
finite values) and FBLD, frontend test isolation, and
docs/development/PROJECT_REVIEW_2026-11-15.md. retro.zip and driveD stay out.
- Merging dev: the catalog and media launches now pass speaker_volume
  (#207); DiskSet::numbered and Session::floppy_media are cfg(any(windows,
  test)) (only Windows code calls them, so Linux release warned).
- export_runtime.py exports docs/DOS_INSTALL_MEDIA.md (DOS_CONFIG.md links it).
- Overlaps open #209 (same test files) and #210 (DB E4 is FSETPM there,
  unsupported in this branch's test): whichever lands second needs a merge.

Local Linux, release: 875 Rust tests pass, 2 ignored; GUI tests 94 run, 6
skipped; 0 rustc warnings (release, dine-library); x86_64-pc-windows-gnu
cargo check (release, dine-library, tests) clean. Not run on Windows.

# PILdos start page: Enter starts DOS — 15 November 2026

Tony found F10 on the setup screen clumsy for every launch. `pil --pildos`
(PILdos.vbs, PILdos.sh, the desktop shortcut) now opens on a start page
when pildos.conf exists, passes the parser and names a program: it shows
the program, command line and drives and the last run's result. Enter (or
F10) starts the program, S/F2/Tab open the setup screen, Esc quits. On the
setup screen Esc goes back to the start page (twice with unsaved changes,
the second dropping them); after a run the start page returns. Without a
file or a program the setup screen opens as before. pildos.conf unchanged.

Local Linux, release: 7 setup tests pass (1 new). In a pseudo-terminal
(--tty): start page, Enter ran FACTOR.COM, a key returned to the start
page, S opened setup, Esc back, Esc quit. Window not run on Windows.

# PC speaker clicks in pil --pildos and --dos-console — 15 November 2026

Tony stopped hearing Landmark's speaker ticks. Not a core regression: Dine
still counts port 61h switch-ons (a 5-tick COM gives beeps 5 with blocks
and with PIL_PRECOMPILED=off). Since #190 the desktop shortcut opens
`pil --pildos`, and the Rust console never played the speaker; only the
Tk terminal did.
- src/dos_host_speaker.rs: each new count plays the Tk terminal's click
  (10 ms, 1200 Hz WAV, at most one per 0.2 s), checked after every
  20,000-step slice. Windows: winmm PlaySoundA, memory, async. Elsewhere:
  `aplay -q` in a thread when on PATH, else silent.
- `speaker_volume` (0..100, default 5) now applies to the Rust console too
  (setup screen field no longer Python only); `--speaker-volume` for
  `pil --dos-console`. A repeated key keeps the last value, as before.
- Still clicks, not tones: no PIT channel 2 waveform, no BEL beep from
  teletype (07h is ignored), no AdLib/Sound Blaster.

Local Linux, release: Rust tests pass (see PR); in a pseudo-terminal with
a stand-in aplay, a 5-tick program gave 1 click (throttle), 0 with
--speaker-volume 0. Windows code type-checks for x86_64-pc-windows-gnu;
no sound was heard here (no audio device).

# TIMEIT /? and full usage — 15 November 2026

Tony's `timeit` on D: printed a usage without /K: driveD\TIMEIT.COM was
the 2 November build (869 bytes), never refreshed from programs/dos.
TIMEIT now takes `/?` (help, exit code 0; with no command it is still
exit code 1), and the help lists /K and /?, COMSPEC /C and the exit
code. `/?X` still goes to the command, as `/KX` does.

Local Linux, release: the TIMEIT unit test passes (3 new cases). Not
run on Windows.
# docs/SHA256SUMS conflicts; workflow-file merges skipped — 15 November 2026

Tony saw #202 conflict in docs/SHA256SUMS (every PR rewrites lines of this
whole-tree hash list, so any two PRs clash there, as with CLAUDE.md).
- tools/update_sha256sums.py rewrites docs/SHA256SUMS from `git ls-files`
  (same format as before; `--check` only reports). It was 30 files out of
  date on dev; regenerated here.
- update-prs.yml: when docs/SHA256SUMS is the only conflict besides the
  union-merged CLAUDE.md, the job regenerates it on the merged tree and
  commits the merge. After a local merge: `python tools/update_sha256sums.py`.

Tony saw #203 still conflicting in CLAUDE.md after #204 merged. The
update-prs job had merged dev into it cleanly, but GitHub refused the push:
the merge brought dev's .github/workflows/check.yml changes, and a
GITHUB_TOKEN push may not change workflow files (no `workflows` permission).
The log said "branch moved", which was wrong. The job now checks for
workflow-file changes first and skips such a branch with a warning that
names the files; that branch needs a hand merge of dev. Every other push
failure is shown as a warning. Bot pushes still create pull_request Check
runs marked "action_required" (awaiting approval); they need no action.

# Protected-mode plan brought up to date — 15 November 2026

Tony asked to keep docs/development/PROTECTED_MODE_PLAN.md current. CPU
increments 1-8 are marked done with their PRs (#104 ... #175, follow-ups
#129, #131, #132, #186); increment 9 (memory above 1 MiB) is partly done by
#138 (16 MiB, AH=88h, CMOS, A20; E801h refused, AH=87h stops); increment 10
(XMS) is not started. The handoff lists the recorded protected-mode program
runs (Doom, 3DBench, Tony's dosbench 3D benchmark, Quake) and the remaining
gaps. Documentation only; nothing was rerun.
# Own DOS programs on D: follow programs/dos — 15 November 2026

Tony's D: (git-ignored driveD) kept old MANDVGA.COM, TIMEIT.COM and
MANDEL.COM after pulls. New pildos.conf key `own_programs` (A..E or none,
default D; setup screen field "Own programs"). Every start that reads the
configuration (dos_config::apply: --pildos, --dos-console, --dos-session,
the Python terminal) copies each file directly in programs/dos next to the
configuration into that drive's host folder (src/dos_own_programs.rs):
missing files are added, a same-named file (any case) is replaced only when
its SHA-256 is listed for that name in programs/dos/versions.sha256 (every
committed version from git history, also former driveD/ ones, plus CRLF
variants of text files and one hand-listed pre-git MANDEL.COM). Other files
are kept and named on the setup screen's status line; nothing is deleted.
A legacy --mount for that letter turns it off; freedos.cmd without a config
copies nothing. tools/dos_program_versions.py rewrites the list (needs full
history); CI runs it with --check. Added programs/dos/MANDELG.PAS (the
Turbo Pascal mode 13h Mandelbrot from driveD/TP/PIL); MANDASP.COM and the
old mode 13h MANDEL.COM were superseded tests (Tony) and stay out.
# Documentation-only changes skip the Rust CI — 15 November 2026

Tony agreed that a PR or push to dev changing only Markdown should not
run the full Windows and Linux build and tests.
- .github/workflows/check.yml: a new `changes` job (Linux) diffs the PR
  from its merge base to its head (the whole PR, not the last push), or a
  push from `before` to the new commit. When every changed file ends in
  .md, the `rust` matrix is skipped; otherwise, or when the range cannot
  be diffed (new branch, rewritten history), everything runs as before.
- The `changes` job always runs the checks that read documentation:
  check_portable_paths, check_program_specific and export_runtime without
  --verify (the runtime tree's Markdown links), about 5 s together.
- dev has no branch protection or rulesets, so no check is required; a
  job skipped by `if` reports success anyway. update-prs.yml is unchanged:
  its pushes start no workflows, as before.

# Fewer merge conflicts between PRs — 15 November 2026

Tony: every merge left the other open PRs conflicting, always in CLAUDE.md
(each PR adds its note at the top).
- .gitattributes: `CLAUDE.md merge=union`. Git keeps both sides' new
  lines instead of a conflict (local merges and the workflow below; GitHub's
  own web merge and its conflict check do not use merge drivers).
- .github/workflows/update-prs.yml: after each push to dev, merges dev into
  every open same-repo PR branch that targets dev and pushes it. Pushes by
  GITHUB_TOKEN start no workflows, so Check is not rerun on each PR; the
  merged result is tested when the PR lands on dev. A branch with a
  conflict outside CLAUDE.md is left alone and named in the job log.
- Sessions working on a PR branch: fetch before pushing, the workflow may
  have added a merge commit.

# Block chains through CALL/RET; code stamps per 64-byte line — 14 November 2026

Tony asked whether a subroutine could become one block (MANDCGA averaged
3.8 instructions per native block, and the DOS loop ran between every
block). src/block_compiler/engine.rs: a block ending in a near jump, Jcc,
LOOP, CALL, RET or store now goes straight on to the block at the new
CS:IP, each with its own entry guard (no return-address prediction: RET
finds whatever block is at its target), until the budget (timer check
every 256 steps), a context change (segments, CRn, tables, TSS, shadows,
flag checkpoint, IF/TF/IOPL/NT/VM) or a fault. Links to the last two
successors skip the lookup and segment/window comparison, never the code
check. The DOS loop chains only with no scan code or mouse event pending.
src/memory.rs CodeWatch counts writes per 64-byte line (was: a 4 KB page
dirty for good), and the decode cache and blocks take a new stamp after a
matching byte compare. Session snapshots gain native_block_runs.

Local Linux, release: 852 Rust tests pass, 2 ignored (3 new in
tests/unit/precompiled.rs; the cache stamp test rewritten for lines).
Full sessions to the key wait, 3 runs each against dev 3919bd8: MANDCGA
about 2.0 s -> 0.9 s, MANDVGA 2.7 s -> 1.5 s; instructions per return to
the DOS loop 3.8 -> 256 (MANDCGA). Not run on Windows.
# Release build warnings — 14 November 2026

Tony saw a mass of warnings from `cargo build --release --locked`. Not stale
code: Cargo.toml builds src/main.rs twice, as the `pil` executable and as the
`dine` cdylib. In the library `fn main` was private and unused, so rustc
called every item only main reaches "never used": 281 warnings on Linux,
427 on Windows (dine_window, dos_host_console, containers, dos_setup and
others the executable does use).
- `pub fn main` makes main a root in the library too; the library-only
  `allow(dead_code)` under dine-library is gone, so that build is checked
  as well.
- The rest were real: dine_display and dos.rs's window frames and ANSI
  preview are reached only from Windows code (now `cfg(windows)`, the frame
  functions also `cfg(test)`); host_argument_alias only from dine_ffi
  (`cfg(feature = "dine-library")`); precompiled::forms only from tests.
  Behaviour unchanged. The ANSI graphics preview in dine_display was already
  unreachable off Windows (dos_session builds Display only on Windows).
- CI: tools/check_build_warnings.py replaces the release build step, for
  the default build and `--lib --features dine-library`, on both hosts.
- Cargo's note that src/main.rs is in multiple build targets stays (it is
  not a rustc warning). `cargo build --release --bin pil` builds only the
  executable, about half the time.

Local Linux, release: 848 Rust tests pass, 2 ignored; 0 rustc warnings for
the release build, the dine-library build and `cargo check --tests`.
x86_64-pc-windows-gnu `cargo check` (release, dine-library, tests): 0
warnings. verify_dine_library.py passes.

# Host pointer over the Dine window — 14 November 2026

Tony saw two arrows over LINES.EXE in the console window: the DOS mouse
cursor (bigger) and the Windows pointer. The console window never hid the
host arrow (only the old separate graphics window did). New setting
`host_pointer=auto|show|hide` in pildos.conf, `--host-pointer` for
`pil --dos-console`, and a "Host pointer" field on the `pil --pildos`
screen (title and file now share the top row so 19 fields fit).
- auto (default): hidden over the window while the INT 33h cursor is shown
  (driver view `visible`); show: never hidden; hide: always hidden. The
  change takes effect at the pointer's next move (WM_SETCURSOR).
- The setup screen and the end of a program show the arrow again. The
  Python terminal ignores the key, as it ignores other unknown keys.

Local Linux, release: 852 Rust tests pass, 2 ignored (4 new: config
parsing, setup field cycling, --host-pointer refusal; 1 render test
updated). Windows code type-checks for x86_64-pc-windows-gnu; the window
was not run on Windows.

# MANDVGA computes every pixel of 640x480 — 14 November 2026

Tony: "Now that VGA is so fast, maybe we should push it to full vga."
MANDVGA.COM used to compute 320x240 points and draw each as a 2x2 block.
It now computes all 640x480 pixels (step 21 = 3.25/640 in 4.12, same
view) and writes each one through write mode 2 with a one-bit mask and a
latch read. Still 8086 only, 4.12 fixed point and 30 iterations: in a
sample of 30,000 pixels 4.12 differs from double precision on 0.9%, all
at the set's edge, and the two pictures look the same, so wider fixed
point was not needed. tests/integration/verify_mandel_vga.py and the ignored Rust
comparison test (dos_backend.rs) now check 640x464 individual pixels.

Local Linux, release: 37.9M -> 150.8M guest instructions to the key
wait; verify_mandel_vga.py passes (296,960 pixels, caption, key exit);
the ignored comparison test passes, interpreter 10.25 s for the whole run
(another engine run shared the machine).
Expect about four times Tony's earlier 2.375 s.

# PILdos.vbs window was hidden — 14 November 2026

Tony: `.\PILdos.vbs` on Windows showed nothing. The launcher starts
`pil.exe --pildos` with WshShell.Run style 0 to hide the console, and
Windows applies that STARTUPINFO show mode to a process's first
ShowWindow call, so the Dine window was created hidden and pil.exe kept
running invisibly. dine_window.rs now calls ShowWindow again when the
window is still not visible (only the first call is replaced).
Windows code type-checks for x86_64-pc-windows-gnu; not run on Windows.

# Graphics-text fonts, window copy/paste, AltGr in --tty — 14 November 2026

Tony's feedback on the console window after #192 (his checkout was on
main, so his runs still had the old window).
- EGA/VGA fonts: the video BIOS area holds an 8x14 font (C000:2000, the
  8x16 one without rows 0 and 15) and the 8x16 font (C000:3000). INT 43h
  starts at F000:FA6E and the mode set points it at 8x14 for mode 10h,
  8x16 for 12h, 8x8 for 04h-06h/0Dh/0Eh/13h. Graphics text in 14/16-line
  cells draws all 256 characters from the INT 43h table (dos_graphics_text),
  instead of stretching the 8x8 font. AX=1130h BH=02h/06h return them;
  BH=05h/07h (9-dot) still stop.
- Window copy and paste (src/dos_console_select.rs): left drag selects
  cells (inverted), Ctrl+Shift+C copies to the clipboard, Ctrl+Shift+V,
  Shift+Insert or right-click without a selection pastes as keys. With the
  program's mouse driver active, Shift+drag selects. Graphics modes copy
  by matching cells against the BIOS glyphs (graphics_text::screen_text).
- `--tty` on Windows: AltGr arrives from crossterm as Ctrl+Alt plus the
  character; typed_mods drops the modifiers for printable characters, so
  @ \ | { [ ] } $ type, and AltGr+9 no longer ends the session as Ctrl+].
- Not a bug: GW-BASIC's Ok under the input line after `LOCATE 25,1: END`
  (row 25 sits outside its scroll area). MANDELG's HUD boxes are the VGA
  BIOS clearing cell backgrounds to 0 in mode 13h.

Local Linux, release: 848 Rust tests pass, 2 ignored (4 new: 2 in
tests/unit/host_console.rs for selection and paste, 1 AltGr, 1 graphics
screen text in tests/unit/dos.rs; 2 font tests updated). Windows code
type-checks for x86_64-pc-windows-gnu; the window and --tty were not run on
Windows.

# Desktop launcher opens the Rust setup screen — 14 November 2026

Tony asked that the desktop launcher use the new Rust PILdos screen.
PILdos.vbs and PILdos.sh (the "PIL DOS" shortcut targets) now run
`pil --pildos`: the Dine window on Windows, the terminal on Linux and
Termux. No Python is needed to start it. `--python` keeps the older Tk
terminal and `--rust-text` still runs `pil --dos-text`; PILDOS_ENGINE picks
the executable, otherwise pil, target/release/pil, then target/debug/pil.
A missing build gives "cargo build --release --locked". makeshortcut.py no
longer needs the image or drive folder (the screen starts from
pildos.conf.example), its Linux entry runs in a terminal, and the
Termux:Widget script no longer starts Termux-x11. freedos.cmd still runs
the Python terminal with COM1 on its console.

Local Linux: shortcut tests 7 run, 1 skipped (Windows only; 3 new, 1
removed); `sh PILdos.sh` in a pseudo-terminal showed the setup screen and
Esc quit. PILdos.vbs was not run (no Windows here).

## Portable paths in every change

Do not commit machine-specific host paths anywhere, including code, tests,
scripts, examples, documentation, HTML, JSON and historical reports. Use relative
paths, configuration, environment variables or paths resolved at runtime. Keep
path-handling fixtures synthetic, without personal home or checkout directories.
Before every commit/PR, review host-path examples and run
`python tools/check_portable_paths.py --self-test`; repeat after edits. DOS guest
paths and standard OS interfaces are separate from host checkout locations.

# VGA text resolution in the Dine console window — 14 November 2026

Tony compared Landmark 6.00 in the `pil --dos-console --window` window with
DOSBox-X: Dine's text was small and coarse (the 8x8 font with each line
drawn twice, 640x400, stretched to a 664x520 window). The window now draws
text mode as a VGA does.
- src/dos_vga_text.rs: 9x16 cells, 720x400 for 80 columns (40 columns are
  360 wide, doubled). The ninth column is the background except for
  C0h-DFh, which repeat the eighth (line graphics). BIOS cursor shapes in 8
  lines scale as the VGA BIOS does (6-7 -> 13-14).
- src/dos_font8x16.txt: Dine's own 8x16 font, drawn for this project:
  letters, digits and punctuation by hand (capitals rows 2-11, small letters
  5-11, descenders to 14); accented letters from those letters plus
  accents; box, block and shade characters computed from line positions;
  00h-1Fh and most of E0h-FFh are the 8x8 rows drawn twice.
- dine_window.rs: the window opens at the largest whole-number size of its
  first picture that fits the desktop (1440x800 on 1920x1080);
  `DINE_WINDOW_SCALE=1..8` overrides. Painting keeps whole-number scaling
  with black borders, or fits with proportions kept when that would use
  under 85% of the room. Mouse positions are taken relative to the picture.
  The same applies to the separate graphics preview window.
- Not changed: the BIOS still reports only the 8x8 font (AX=1130h BH=06h
  stops), and fonts a program loads into plane 2 are not shown.

Local Linux, release: 844 Rust tests pass, 2 ignored (3 new in
tests/unit/host_console.rs). Windows code type-checks for
x86_64-pc-windows-gnu; the window was not run on Windows.

# PIT reads never repeat a count; Landmark 6.00 CPU/FPU type — 14 November 2026

Tony's Landmark System Speed Test 6.00 (dosbench MARKS\LM60, local only)
showed "Intel 80386SX" and a garbage FPU type under --fpu 80387.
- CPU: Landmark tells DX from SX by timing 300x32 ROR dword [SI] at SI=2
  and SI=3 with PIT channel 0 (latch, read low/high); a difference above
  100 counts means a 16-bit bus. It first waits for the counter to reload
  by reading until a count is not below the previous one. On a fast host
  two reads could see the same PIT clock, so that wait ended at once and
  a measurement could span a reload (a local interpreter run measured -82
  counts). Each guest access to ports 40h-43h and 61h now sees at least
  one new PIT clock (838 ns), as an AT bus I/O cycle (about 1 us) does:
  Dine waits on the host clock for at most one PIT clock. Without a host
  clock (headless) time stays at zero, as before.
- Still open: the measurement itself is host time, and host jitter of
  more than 42 us (100 counts) in a ~3 ms loop still reports SX now and
  then (local: 1 of 4 runs SX, before and after this change).
- FPU: on a 386 with CR0.ET set, Landmark presets C3-C0 to 1 with FLDENV
  and runs FYL2XP1 on ST0=0.4, ST1=1. It expects status 4F20h or CFA0h
  (C1 still 1) for an Intel 387, 4D20h or CDA0h for ULSI/Cyrix, 0800h for
  IIT. Our FYL2XP1 is correctly rounded (log2(1.4) is 0.25 ulp above the
  truncated value) and clears C1, as the Intel SDM defines it, so it gets
  4D20h; the ULSI/Cyrix follow-up (FSTP with 53-bit precision, 220h here)
  matches neither and Landmark shows an index past its FPU name table.
  Not changed: the real 387's result bits or C1 for this input are not
  documented here, and no 387 reference was run.

Local Linux, release: 843 Rust tests pass, 2 ignored (1 new: back-to-back
PIT reads and pit_io on a host clock). LM60.EXE in a --dos-session with
clock 7200 and --fpu 80387: 80386DX in 3 of 4 runs, FPU type unchanged.

# PILdos setup screen: pil --pildos — 14 November 2026

Tony asked for a PILdos GUI configuration screen and launcher, in Rust (the
interface is moving off Python), with pildos.conf unchanged. `pil --pildos`
(src/dos_setup.rs) is an 80x25 setup screen drawn by the --dos-console
front ends: the Dine window on Windows, the terminal elsewhere (`--tty`).
- One field per documented key (program, args, A-E, country, fpu, mouse,
  ansi, utc_offset, com1, speaker_volume, headless, shell, rust_graphics,
  engine; the last six marked as Python terminal only). Enter edits or
  cycles, Del removes, F2 saves, F10 saves and starts, Esc quits (twice
  with unsaved changes). A missing file starts from pildos.conf.example.
- src/dos_config_edit.rs saves in place: comments, order, key spelling
  (`D:`, `#@program=`, `utc-offset`), spacing, CRLF and BOM stay; only a
  changed value's line is rewritten; the same parser checks before writing.
- F10 runs the program in the same front end with the config's drives,
  country, fpu, mouse, ansi and utc_offset; a key after it ends returns to
  the screen, Ctrl+] ends it early.
- `pil --dos-console` now takes fpu, mouse, ansi and utc_offset from the
  configuration too (options override), and starts the configured program
  and args when PROGRAM is omitted. dos_config parses utc_offset as the
  Python terminal does (hours or +HH:MM, -12:00..+14:00) and checks
  speaker_volume 0..100 and duplicate fpu/mouse/ansi/utc_offset. An empty
  PILDOS_CONFIG now means unset, as in the Python terminal.

Local Linux, release: 831 Rust tests pass, 2 ignored (7 new: 5 in
tests/unit/dos_setup.rs, 2 in tests/unit/dos_config.rs). In a
pseudo-terminal: --pildos --tty showed the screen, Mouse turned on, F10
saved (mouse=true appended, other lines untouched), ran a DOS hello, showed
"press a key", and returned to the screen; Esc quit. Windows code
type-checks for x86_64-pc-windows-gnu; the window was not run on Windows.

# Debug registers and the reset TR — 14 November 2026

Tony's stop log for a 3D benchmark in his dosbench menu (a DOS extender
in 32-bit protected mode, CR0=13h) had two stops:
- `0F 23 C0` (MOV DR0,EAX) at 0018:2B26 was #UD. MOV to and from DR0-DR7
  (0F 21/0F 23) now decode, through the same read_control/write_control
  PIL as MOV CRn, with debug registers numbered 8-15. They need CPL 0
  (#GP(0) above it and in V86 mode), take register operands only and
  leave the arithmetic flags undefined. Values are stored as written in
  SegmentState::debug (DR0-DR3, DR6, DR7; DR4/DR5 reach DR6/DR7, as on
  later CPUs, since the 386 calls them reserved). Reset values follow the
  Intel SDM table 9-1 (DR6 FFFF0FF0h, DR7 400h). Breakpoints are not
  modelled: DR7 with L0-G3 or GD set stops (UnsupportedControl, register
  15) instead of being stored and never firing. The trace now includes
  the debug registers.
- `JMP FAR 0070:0000` to a TSS at 0018:3E93 gave #TS(0) 1,661 times and
  then a triple fault. The extender never runs LTR, and Dine's TR was all
  zero, which task.rs refused as an invalid old TSS. TR now starts as
  after a 386 reset (Intel SDM table 9-1: selector 0, base 0, limit
  FFFFh; type busy 386 TSS, as in Bochs), so the old task is stored at
  linear 0-67h and the switch goes ahead, as on hardware. JMP and IRET
  clear the old busy bit in the GDT entry TR's selector indexes without
  checking it again (entry 0 after reset), as Bochs does. The repeats
  came from the extender's own #TS handler returning to the JMP; the
  delivery itself was as the 386 does it, so it is unchanged.

Local Linux, release: 812 Rust tests pass, 2 ignored (2 new: debug
register moves in tests/unit/protected_mode.rs, a switch before any LTR
in tests/unit/task.rs). The generated-backend suite has 280 cases (2 new:
debug_registers, pm_task_reset_tr). The benchmark itself (Tony's, local
only) was not run here; test386 and SingleStepTests were not rerun.

# DOS console in Rust: pil --dos-console — 13 November 2026

Part 2 of #183. Tony chose "Rust window as the whole console" and asked
that tty sessions keep full CLI editing. src/dos_host_console.rs runs a
`--dos-session` Session in process (dos_session.rs `open` now builds it for
both). Same options as --dos-session, plus --tty/--window, --mouse,
--ansi, --country, --utc-offset (default: host time zone).
- Keys become IBM AT BIOS words (Ctrl/Alt/Shift tables for F1-F12, arrows,
  editing block, Tab/Enter/Backspace; CP437 and Nordic scan codes) and go
  through the BIOS ring or IRQ1, as session keys do. So the program's own
  editing works: FreeCOM history and cursor keys (the COM1 route of #178
  lost them).
- --tty (default off Windows): raw terminal (stty on Unix; console modes
  and ReadConsoleInputW with scan codes on Windows), alternate screen,
  changed rows redrawn in ANSI 16 colours with IBM glyphs, BIOS cursor.
  Ctrl+] quits. On Windows graphics open the window too.
- --window (Windows default): dine_window.rs takes keys (WM_CHAR/
  WM_SYSCHAR, WM_KEYDOWN for untyped keys, AltGr), mouse and focus;
  text drawn with the 8x8 ROM font doubled to 8x16 and a blinking BIOS
  cursor; graphics through desktop_vga_frame.
- Not yet: speaker, drive menu, copy/paste, program fonts, blink attribute,
  COM1 output. docs/DOS_CONSOLE.md.

Local Linux release: 815 Rust tests pass, 2 ignored (7 new in
tests/unit/host_console.rs, including an EXEC child's mode 12h frame for
#177). FreeCOM from FD14LITE.img in a pseudo-terminal: Up recalls, Left and
insert edit, MANDVGA from D: shows the graphics note, a key returns to the
prompt, Ctrl+] quits. Windows code type-checks for x86_64-pc-windows-gnu;
not run on Windows.

# Precompiled instruction forms and run-time blocks — 13 November 2026

Tony asked to integrate native Rust compiling into the shared libraries
(tracking issue #183). Step 1-3 of docs/development/BLOCK_COMPILER.md; one
`pil` binary and the `dine` library, the same for every program.
- `pil --emit-precompiled-forms src/precompiled/forms.rs [--check]`
  enumerates the real-mode decoder and writes one Rust function per PIL
  form (2,669 forms, 13.5 MB, committed, `linguist-generated`). Immediates
  that varied between enumerated decodes are run-time slots; the rest are
  literals checked at lookup. CI fails when the file is stale: regenerate
  it after any decoder, ISA or emitter change.
- src/block_compiler/engine.rs: the DOS loop plans blocks (at most 16
  straight-line PIL instructions; ends after control transfer, store,
  context write, interrupt shadow, TF/IF/IOPL/NT/VM write) and runs one per
  loop iteration with entry guards (segment state, fetch window, unchanged
  bytes). Port I/O, 80387, INT, HLT and 0000h-0FFFh, A0000h+ never join.
  Probe instruction mixes are unchanged.
- `PIL_PRECOMPILED=off` interpreter only; `verify` native and interpreter
  in lockstep (copies RAM each step, slow). Protected-mode and 32-bit-stack
  forms are not in the table yet (interpreter).

Local Linux release: 808 Rust tests pass, 2 ignored (5 new in
tests/unit/precompiled.rs: >10,000 sampled forms against the interpreter
on full state, blocks against the interpreter per slice on 4 fixtures and a
self-modifying loop, lockstep verify). GUI tests 77 run, 6 skipped. Probe
1M steps, whole process, reports identical: MANDEL 143 -> 71 ms, MANDCGA
240 -> 58 ms; verify_mandel_vga.py 9.5 s -> 2.6 s. Release build about
1 m 40 s here, binary 8.5 MB.

# AT coprocessor ports F0h and F1h — 13 November 2026

Tony's 80387 Mandelbrot in Turbo Pascal 7.0 ({$N+} {$E-}) stopped on
"OUT to port 00F0h (coprocessor control) is not modelled". The Turbo
Pascal runtime writes 0 to port F0h before its coprocessor probe (FNINIT,
FNSTCW) and again in its IRQ13 (INT 75h) handler, as AT software does.
- OUT F0h (any byte) clears the AT busy latch that the 287/387 ERROR#
  output sets and that raises IRQ13. This FPU finishes each instruction
  before the next and stops on an unmasked exception, so the latch is
  never set: the write changes nothing, with or without --fpu 80387.
- OUT F1h resets the coprocessor: the 80387 goes to its FNINIT state
  (Fpu::reset); with no coprocessor nothing receives it.
- IN from F0h/F1h and word OUT still stop.
- Next stop for the program with --fpu 80387 (local): DE F9, FDIVP
  ST(1),ST computing 1/0 in the runtime's 287/387 test (FLD1, FLDZ,
  FDIVP, FLD ST, FCHS, FCOMPP, FSTSW m16). That needs masked
  divide-by-zero giving infinity, infinity compares, FCHS (draft #181)
  and FSTSW m16, which are 80387 phase work. With --fpu none the
  program prints "Numeric co-processor required" and exits, as on a
  machine without one.

Local Linux, release: 806 Rust tests pass, 2 ignored (3 new in
tests/unit/fpu.rs). TPC.EXE 7.0 (Tony's, local only) under FreeCOM from
FD14LITE.img compiles MANDELFP.PAS (93 lines); the EXE then runs past
port F0h to the FDIVP above.

# PIL and Dine are program-independent libraries — 13 November 2026

Standing rules (Tony, 13 November 2026):
- **PIL and Dine are always program-independent libraries, used the same
  way everywhere.** No tool, build step or CI job may generate a `pil`
  engine, backend, Dine library or translator for one guest program.
  Precompilation is not a JIT, but it is not exempt. A `Dine_<program>`
  launcher is allowed: a tiny loader plus the guest bytes that loads the
  shared dine library and contains no copy of Dine or PIL (Tony: "as long
  as they contain not dine or pil they are fine"). See docs/DINE_EXECUTABLES.md.
- **No program-specific code in general files.** src/, isa/, Cargo.toml and
  every script in tools/ except tests, benchmarks and fixture builders model
  the CPU, DOS, BIOS and devices for every program: no program or file
  names, hashes, PSP or command-line checks, no addresses or values taken
  from one program's run. Model the documented behaviour (FreeDOS kernel,
  RBIL, Intel manuals) and test it with an original fixture; the program's
  story goes in docs/, CHANGELOG or a test. Exempt: Rust #[cfg(test)]
  items, tests/, fixtures, docs and root launchers.
- `python tools/check_program_specific.py --self-test` runs first in Windows
  and Linux CI. It flags guest program names, X.COM/X.EXE-style literals,
  64-hex hashes, any use of the removed per-program build interfaces outside
  docs and comments, and tracked host executables or shared libraries (DOS
  fixtures in programs/ are inputs). An interface name may be allow-listed
  in tools/program_specific_allow.txt as PATH | TEXT | REASON.

This PR replaces #173 (Tony found it disappointing) and takes its useful
parts: the guard, the explicit headless `--shell` (no shell guessed from a
program name), the reworded comments, the case manifest for any COM with a
cases.json, and vga_planar::Planar::controller_io shared VGA port rules.
- Removed: the linked shadow engine (build.rs, PIL_SHADOW_SOURCE,
  dos_compile.rs, `--emit-dos-backend`), the standalone translator
  (dos_standalone.rs, dos_translate.rs, dos_runtime.rs,
  dine_native_video.rs, `--emit-dos-standalone`), their build/verify
  scripts, two GUI tests,
  ProgramIdentity / active_program in Dine, and tracked scratch .exe and
  generated .rs files. Their docs are in docs/history/precompiled/.
- Kept in src/block_compiler/ (compiled, tested, not wired to a command):
  sites (Site, InstructionProfile, BlockPlan), codegen, guards and a
  recorder without program identity. The InstructionBackend hook, native.rs
  backend comparison and the program-independent `dine` cdylib stay; the
  cdylib is now tested by tests/integration/verify_dine_library.py through ctypes.
  tests/integration/verify_dos_demos.py checks FACTOR, RECURFIB and the MZ demo in Dine.
- The full blocks design is on dev (block PRs #133, #134, #140, #164, #167;
  NATIVE_DOS_ARCHITECTURE.md, COMPILER_REUSE.md, BLOCK_EXECUTION_UPGRADE.md);
  Tony's 10 November stashes hold nothing missing. Details and the
  integration route: docs/development/BLOCK_COMPILER.md. Issue #148 is
  obsolete.

Local Linux, debug: 802 Rust tests pass, 2 ignored; GUI tests 77 run, 6
skipped, all pass. verify_dine_library.py, verify_dos_demos.py and
verify_ansi_mandel.py pass.

# INT 33h mouse driver completed — 13 November 2026

Tony asked to check the mouse support and finish what was missing. This
builds on draft #170 (event callbacks) and is checked against RBIL's INT 33h
list and CuteMouse 2.1, the FreeDOS driver (FD14LITE.img CTMOUSE package:
its INT33.LST and source were read for behaviour, nothing was copied).
- Callback fixes to #170: the call mask keeps the low byte and accepts
  CX=FFFFh (bits 7-15 are unused, not an error); AX holds only the
  conditions in the call mask; SI/DI are the motion counters that AX=000Bh
  reads (CuteMouse), not the movement since the previous event; IF stays
  set in the handler, as CuteMouse does STI before the call.
- New functions: 09h graphics cursor shape and 0Ah software text cursor
  masks; 0Dh/0Eh/12h/1Ch/1Dh/22h accepted with no effect, as in CuteMouse;
  10h update region; 13h, 1Ah/1Bh threshold and sensitivity (stored, no
  acceleration); 14h exchange handlers; 15h/16h/17h save and restore the
  driver state (158 bytes, BX ignored as Turbo Pascal's IDE passes garbage;
  a buffer without the driver's signature is refused); 1Eh page; 1Fh/20h
  disable/enable; 23h language; 24h version 7.05, PS/2, IRQ 0. 21h now
  resets the driver state like 00h. Physical buttons survive a reset.
- Cursor drawing: the session applies the text cursor masks to the screen
  copy it sends (mouse_drawn), never to B800h; the Tk terminal draws an
  AX=0009h shape in graphics modes, its own arrow before one is defined.
- Still not implemented (visible stops): 11h, 18h/19h, 25h, 27h and later,
  the hardware text cursor; no IRQ12/PS/2 device; the native Dine window
  and compiled DOS programs get no mouse input.

Local Linux: 815 Rust tests pass, 3 ignored (11 new mouse tests); Python
terminal tests 51 run, 4 skipped (1 new). MOUSECALL.COM in a scripted
session: callback on left click, clean exit. Tony's Turbo Pascal 7.0
TURBO.EXE (driveD\TP\BIN, local only, /SD:\ for its swap file) under
FreeCOM with the mouse on: #170 alone stopped at AX=0015h; now the IDE runs
and a click on File opens the menu. FreeDOS EDIT 0.9a from FD14LITE.img
(SHA256 f539d456...): a click on File opens the menu. No FreeDOS probe rerun
(the probe never enables the mouse).

# test386 to POST FFh: ENTER frame pointer, SHL/SHR CF — 13 November 2026

Follow-up to protected-mode increment 7 (#172). Both test386 ROMs (64 KB
and 128 KB, built locally) now run every POST to FFh, and the POST EEh
output matches test386-EE-reference.txt line for line (44,926 lines).
- POST 1Ah did not stop on the ring-3 #PF case, as noted before, but on an
  earlier `o32 ENTER 8,4` on a 16-bit stack with ESP=10000h. The 386 takes
  the frame pointer as ESP after the 16-bit push, so EBP and the pushed
  frame pointer keep the upper half of ESP; PIL zeroed it. SingleStepTests
  always has that half zero, so it could not tell (src/guest.rs, enter.pil).
- POST EEh: SHL and SHR with a count equal to the operand width now set CF
  to the last bit shifted out (bit 0 for SHL, the sign bit for SHR), as
  the 386 does, and CF is defined there. Above the width it stays
  undefined (zero, marked). isa/i386/shl.pil, shr.pil.
- `--run-rom` writes bytes sent to port E9h to stdout (test386 with
  `OUT_PORT equ 0E9h`); a DOS session still ignores the port.

Local Linux, release: 806 Rust tests pass, 3 ignored (4 expectations
changed: ENTER with a nonzero ESP upper half, the shift oracle, the
host-CPU shift policy and the paging ENTER retry). The host-CPU oracle
now compares CF at a count equal to the width and agrees.
tests/integration/verify_descriptions.py: 59,940 shift cases pass. SingleStepTests/80386
for the shift and ENTER files (29 files, 72,500 cases): 70,728 pass, up 62
(D2.5 2,404 -> 2,426, D3.5 2,459 -> 2,499), no new failures, 0
generated-backend disagreements. The full suite was not rerun.

# Protected mode, increment 7: task switching — 13 November 2026

Protected-mode plan increment 7 (#128 was V86 mode; #129, #131 and #132
were its follow-ups).
- New src/task.rs, shared by both backends (embedded in generated Rust
  next to privilege.rs) and interrupt delivery: far JMP and CALL to an
  available 286/386 TSS or through a task gate, exceptions and INT n
  through IDT task gates, and IRET with NT set (new PIL token
  `task_return_if`, which ends the instruction as a gate CALL does).
- The old task's EIP, EFLAGS, registers and selectors go to its TSS (386
  or 286 layout; IRET stores NT clear). JMP and IRET clear the old busy
  bit; CALL and interrupts write the back link and set NT; JMP leaves NT
  as each TSS has it. The new task's registers, EFLAGS, EIP, LDTR,
  segments and, from a 386 TSS while paging is on, CR3 are loaded; TR
  takes the new TSS (busy) and CR0.TS is set. A 286 TSS gives FFFFh upper
  register halves and null FS/GS; a 386 TSS with VM enters V86 mode. An
  exception's error code goes on the new task's stack.
- Faults: #GP for a busy or non-TSS target or too low a DPL, #NP when
  not present, #TS for a short TSS, a bad LDT or a bad new segment. Not
  modelled: the 386 raises the last group in the new task after the
  switch; here every check comes first and the old task stays as it was.
  New-task descriptor reads and the error-code push use the old CR3; the
  TSS T bit is ignored.
- Transfer (privilege.rs) gains a task part; commit takes EFLAGS and its
  undefined markers. Gate gains `task` for IDT task gates. Far JMP and
  CALL now flush lazy flags, since a task switch stores EFLAGS.
- CLTS wrote only the low CR0 word, clearing PG (found by test386 POST
  22h, whose TS handler runs CLTS with paging on). It now keeps every
  other CR0 bit and needs CPL 0 (#GP(0) above it and in V86 mode).

Local Linux: 806 Rust tests pass, 3 ignored, release (7 new in task.rs;
2 older expectations changed from a stop to a task gate and a task
return). The generated-backend suite has 278 cases (1 new: pm_task, CALL
to a TSS and IRET back). test386 with the 128 KB ROM (built locally,
scratchpad only) now passes POST 22h, all of its task-switch tests, then
0Bh-19h, and stops in POST 1Ah (ENTER at ring 3 on a supervisor stack
page) as the 64 KB ROM does. SingleStepTests/80386 was not rerun.

# Observed DOS native blocks — 9 November 2026

The DOS recorder profiles the requested executable through bounded slices,
then builds the observed PIL code as one Rust module linked with Dine.
Generated sequences of up to 16 instructions now execute before per-instruction
decoding. Inlined helpers permit Rust optimization across a sequence; stores
and control transfers terminate it. Entry checks executable, machine/fetch
context and code bytes; small budgets, changed code, REP, paging and installed
timer handlers retain the instruction path. EXEC saves/restores program identity.

`python tools/build_dos_shadow.py programs/dos/MANDVGA.COM --verify` builds a
host-specific service under shadow/<os>-<cpu>/<guest-sha256>, with a manifest.
The existing frontend provides graphics. See docs/DOS_NATIVE.md for the build,
verification commands, scope and remaining work.

Local Windows x86-64 release, 3 samples: interpreted median 8.942918 s,
native-block median 2.696277 s (3.317x). Each native draw executes 9,312,992
blocks / 37,555,373 guest instructions in blocks. Complete VGA planes, palette,
caption, exposed CPU state, step counts, key exit and text-mode restoration
match. Three generated guard/state tests pass. Timing includes graphics and
protocol transfer, excludes setup/profile/build; not 386 cycle timing.
Other local checks: 660 Rust tests pass, 2 ignored; standalone runtime export
and comparison pass. Independent native VGA oracle: 296,960 pixels, caption
and key exit pass. Python frontend tests: 48 pass; the localhost TCP test is
blocked by this session's network permissions (WinError 10013).
This is bounded block execution with fallback, not yet standalone translated
applications linked only to a DOS library or background dynamic loading.

# SMSW r32 with paging — 8 November 2026

The 128 KiB test386 ROM stopped in POST 22h before its first task switch:
its TS-check handler compares `SMSW EAX` with `MOV EBX,CR0`, including PG.
The former zero-extended the low MSW and lost bit 31. The high half of SMSW
r32 is architecturally undefined; this profile selects the modeled full CR0.
`read_msw32` supplies that value without making SMSW privileged. Word and
memory forms remain 16-bit. With the local ROM the next stop is INT 28h to
an unimplemented task gate; task switching itself is not implemented here.

# test386 128 KB ROM in the ROM runner — 8 November 2026

Tony asked for 128 KB ROM support, because only test386 built with ROM128
has the task-switching tests (POST 22h) that increment 7 needs.
- `pil --run-rom` (src/dos.rs run_rom) takes a 64 KB or 128 KB image. The
  ROM ends at FFFFFh either way, so a 128 KB one starts at E0000h; the whole
  image is read-only. Other sizes are refused.
- Not modelled: the alias at FFFE0000h (RAM is 1 MB; test386 stays in the
  first megabyte after the reset jump, as its header says).

Local Linux: 652 Rust tests pass, 1 ignored (1 new: a 128 KB ROM that jumps
from the reset vector into its lower half, and a 96 KB image refused).
test386 with ROM128 equ 1 (built locally, scratchpad only) passes POST
00h-21h and stops in POST 22h on #GP(00A8h) at 00C0:0012: a task switch,
which is increment 7. The 64 KB ROM runs as before.

# ARPL leaves an unchanged memory selector alone — 8 November 2026

Follow-up to increment 6 (#128). test386 POST 17h runs ARPL [mem],BX with
DS read-only and an RPL that already matches: the 386 neither writes nor
faults (Bochs faults, which is why test386 has a BOCHS switch for it).
- New PIL token `store_if address input predicate`: a store staged only
  when the bv1 predicate is one; when it is zero there is no translation,
  write check or store. Interpreter, generated Rust and the explain view.
- isa/i386/arpl.pil stores a memory destination with `store_if ... raise`;
  the register form is unchanged.

Local Linux: 651 Rust tests pass, 1 ignored, release and debug (the ARPL
test gains the unchanged-selector case, writable and read-only). The
generated-backend suite has 276 cases (1 new: pm_arpl). test386 now passes
POST 17h-19h and stops in POST 1Ah (ENTER at ring 3 on a supervisor stack
page, seen earlier with a local build). SingleStepTests/80386 was not rerun:
it has no 63h files, and other stores take the same path as before.

# Protected mode, increment 6: virtual-8086 mode — 8 November 2026

Protected-mode plan increment 6 (#124 was privilege levels).
- V86 mode is protected mode with a V86 CS cache (SegmentCache::v86: base
  selector*16, limit FFFFh, DPL 3; SegmentState::v86) and EFLAGS.VM. CPL
  is 3 there, for privilege and paging checks alike.
- IRETD at CPL 0 with VM in the popped flags enters it: far_return takes
  an optional bv1 operand and pops ESP, SS, ES, DS, FS and GS; PIL sets VM
  with the new `flag VM`. Elsewhere VM in an IRET frame is ignored.
- In V86 mode segment loads, far JMP/CALL/RETF and IRET (iret.pil) work as
  in real mode; ARPL, LAR, LSL and the 0F00 group are refused as in real
  mode. CLI, STI, PUSHF, POPF, IRET, INT n, INT3 and INTO need IOPL 3,
  else #GP(0) (raise_unless now takes vector 13 for #GP(0)); POPF and IRET
  never change IOPL there. HLT and MOV CRn are #GP(0); I/O always goes
  through the TSS I/O bitmap.
- Interrupts and exceptions from V86 mode (src/interrupt.rs) go only to a
  nonconforming ring 0 handler (else #GP(selector)), on the TSS ring 0
  stack, pushing GS, FS, DS and ES before SS, ESP, EFLAGS, CS and EIP and
  then nulling those four. Dine and the ROM runner deliver from V86 mode
  through the IDT.
- Not yet: task gates and TSS jumps (increment 7). The fixed-image
  generated backend decodes each instruction once at the starting mode, so
  its V86 case keeps 16-bit code on both sides of the IRETD.

Local Linux: 650 Rust tests pass, 1 ignored, release and debug (6 new in
v86.rs; 3 older tests that faked V86 with VM in real mode now use a V86 CS
cache). The generated-backend suite has 275 cases (1 new: pm_v86).
test386 passes POST 21h (its V86 tests); POST 22h has no tests in the
64 KB ROM, so it runs on through 0Bh-16h and stops at POST 17h on the
ARPL write-back to a read-only memory operand (known since increment 5).
SingleStepTests/80386 run 10 (local; iret.pil, PUSHF/POPF and the far
transfer descriptions changed): pass 1,621,228 as in run 09, 0
generated-backend disagreements in 2,379 programs.

# CUBE3 header text: AH09h on the page in BH — 8 November 2026

Tony's CUBE3.BAS (SCREEN 9 with two pages) showed no header lines, only one
letter flashing in the left column. GW-BASIC prints on the hidden page with
INT 10h AH=02h and AH=09h, BH=active page. In planar modes Dine read the
cursor and drew the glyph on the displayed page (0040:0062) instead, so every
character landed in one cell of the shown page. AH=08h/09h/0Ah now use the
page in BH in modes 0Dh/0Eh/10h/12h, as the IBM EGA BIOS does; CGA modes and
13h keep page 0, and AH=0Eh and scrolling stay on the displayed page.

Local Linux: 645 Rust tests pass, 1 ignored (1 new). Tony's GWBASIC.EXE with
CUBE3.BAS (local, not in the repo): both header lines on every shown frame,
no stray letter.

# Protected mode, increment 5: privilege levels — 8 November 2026

Protected-mode plan increment 5 (#123 was IDT delivery).
- New src/privilege.rs, shared by both backends (embedded in generated
  Rust) and interrupt delivery: far JMP and CALL through 286/386 call
  gates; CALL to an inner level takes SS:ESP for the target DPL from the
  TSS and copies the gate's parameter count; RETF (with imm16) and IRET to
  an outer level pop SS:ESP and null ES/DS/FS/GS more privileged than the
  new CPL. New PIL tokens far_jump, far_call, far_return.
- Interrupts and exceptions from ring 3 to a nonconforming ring 0 handler
  switch to the TSS stack and push the old SS and ESP.
- New ExecError::InvalidTss{eip,error_code} (#TS, vector 10, trace code
  15). SegmentAccess::Data now keeps the descriptor DPL.
- Privileged instructions above CPL 0 are #GP(0) instead of stopping
  (require_ring0; HLT too). CLI/STI use require_iopl. PUSHF/POPF work at
  any CPL; POPF changes IOPL only at CPL 0 and IF only where CPL <= IOPL.
- I/O permission (check_io, and Dine's own port handling in protected
  mode): above IOPL the 386 TSS I/O bitmap decides; a 286 TSS or a bit past
  the TSS limit is #GP(0).
- Descriptor-table, TSS and inner-stack accesses are supervisor-level
  (Ram::as_level, store_as). Not yet: a segment load's accessed-bit store
  at CPL 3 is still made at user level.
- Not yet: V86 mode (increment 6), task gates and TSS jumps (7).

Local Linux: 638 Rust tests pass, 1 ignored, release and debug (7 new in
privilege.rs; 8 older expectations changed from a stop to #GP). The
generated-backend suite has 274 cases (1 new: pm_rings; four CPL 3 cases
now end in #GP). test386 passes POST 20h and stops at POST 21h on IRETD to
V86 mode. A local build that skips POST 21h-22h (scratchpad only) runs
0Bh-17h and stops at POST 17h on ARPL with a read-only memory operand
(the 386 does not write back an unchanged selector; arpl.pil does). With
that one ARPL removed it runs 18h-1Ah and stops in POST 1Ah (ENTER at
ring 3 on a supervisor stack page).
SingleStepTests/80386 run 09 (local; real-mode far CALL/JMP/RETF now go
through privilege.rs): pass 1,621,228 as in run 08, 0 generated-backend
disagreements in 2,379 programs. Its generated runner needed the PageFault,
SegmentNotPresent and InvalidTss arms (it had not been rerun since #122).
After merging dev (SysInfo 8): 642 Rust tests pass, 1 ignored (release).

# SysInfo 8: text-mode font plane, DOS default divide handler — 8 November 2026

Tony's DOS benchmark menu (driveD\dosbench), option k (Norton System
Information 8.0, MARKS\SI8\SYSINFO.EXE with NLIB200.RTL) gave two stops in
his stop log: "VGA sequencer register 04h value 07h" at 4EFE:0016 and a
divide error at 3365:0086 (F7 F3, DIV BX with BX=0).
- 4EFE:0016 is not mode X. It is the standard font-access sequence (map
  mask 04h, memory mode 07h, GC mode 00h, miscellaneous 04h, read map 02h),
  which SysInfo uses to put its own glyphs (61 of them: frames, scroll bars,
  check boxes) into plane 2 in text mode. src/dos_vga_font.rs: while the
  registers select A0000h with odd/even and chain-4 off, the four planes
  are Ram's planar window (same engine as vga_planar); otherwise they are
  kept aside and A0000h is ordinary RAM again. A text-mode set clears them.
  Chain-4, graphics mode, the mono map and shift/256-colour bits stay
  refused in text mode. Not modelled: the BIOS 8x16 font (plane 2 starts
  as zeros) and showing program glyphs (the terminal draws with the host
  font, so SysInfo's frames appear as CP437 box characters).
- 3365:0086 is SysInfo's I/O delay calibration: PIT channel 0 counts read
  around 100 LOOPs, minus an empty measurement. Under the host-time PIT the
  difference can be 0 on a fast host (Tony's twice; never in 3 local runs),
  and 100/0 faults. Vector 0 now starts at its entry (F000:F000), and a #DE
  there runs the FreeDOS kernel's default handler (entry.asm
  reloc_call_int0_handler): "Interrupt divide by zero, stack:" plus 13
  stack words in hex through BIOS teletype, then exit with errorlevel 127.
  A program's own INT 0 handler is used as before; with INT 10h hooked, or
  vector 0 cleared to 0000:0000, it still stops.
- SysInfo's next stops, answered as the FreeDOS kernel does: INT 21h
  AH=DCh (unsupported function, AL=00h), AX=5F44h and other AH=5Fh
  redirector calls except 07h/08h (CF=1, AX=0001h, from int2f.asm's
  "redirected INT21/5F44"), INT 2Fh AX=D701h (no Banyan VINES) and B800h
  (no network) return unchanged.
- Next SysInfo stop (local run, not fixed): a byte write to C000:0000 at
  3517:72D6. Dine's C000-FFFF area is read-only RAM, so a write faults;
  on real hardware a ROM write is ignored. That is a memory-model change
  in src/memory.rs, shared by both backends.

Local Linux: 610 of 611 Rust tests pass (5 new: dos_vga_font 3, divide
handler 2; 4 older tests updated). host_cpu_alu fails on this cloud host
with and without the change. FD14LITE.img (SHA256 f539d456...) probe at
10,000 steps unchanged: 151/156 imported, 53 exits.
After merging dev (paging, IDT delivery): 635 Rust tests pass, 1 ignored,
host_cpu_alu included.

# Protected mode, increment 4: IDT delivery and IRET — 8 November 2026

Protected-mode plan increment 4 (#122 was paging).
- src/interrupt.rs `deliver` (ROM and Dine runners): protected-mode
  exceptions, INT n, INT3 and INTO go through 286/386 interrupt and trap
  gates (SegmentState::interrupt_gate, interrupt_target in src/address.rs)
  to a code segment at the current level or a conforming one. Frames are
  words or dwords by gate size, with the error code for #DF, #NP, #SS, #GP
  and #PF; EXT is set unless INT n is delivered. #PF writes CR2.
- Faults during delivery: delivered in turn, or as #DF (error 0) by the
  386 table; a fault while delivering #DF is a shutdown (triple fault).
- New ExecError::SegmentNotPresent{eip,error_code} (trace code 14) replaces
  Exception{vector:11}, so #NP carries its selector.
- IRET/IRETD in protected mode: isa/i386/iret_protected.pil, same level;
  IOPL only at CPL 0, IF only where CPL <= IOPL; NT=1 and VM=1 at CPL 0
  stop (InvalidContext).
- Dine's BIOS/DOS INT n intercepts now run in real mode only. The ROM
  runner accepts --steps up to 1,000,000,000.
- Not yet: inner-level stack switch through the TSS, IRET to an outer
  level, task gates, protected-mode IRQs.

Local Linux: 631 Rust tests pass, 1 ignored (9 new in pm_interrupts.rs; two
#NP expectations now name the selector). The generated-backend suite has 273
cases (1 new: pm_iret). test386 still stops at POST 20h (its IRETD to ring
3); POST 20h-22h and 0Bh all need ring 3, so increment 5 is next. A local
build that skips them runs POST 0Ch-10h and stops at 11h (ring 3 again).
SingleStepTests/80386 was not rerun (real-mode paths unchanged).

# Protected mode, increment 3: paging — 8 November 2026

Protected-mode plan increment 3 (#116 and #117 were increment 2).
- MOV CR0 sets and clears PG (PG without PE is #GP(0)); MOV r32,CR0 reads
  it; LMSW keeps it (isa/i386/lmsw.pil now reads all of CR0). SegmentState
  and Image hold `paging`; traces include it.
- src/memory.rs: while PG is set, every access (fetch, data, descriptor
  reads) walks the PDE at CR3 and the PTE, with no TLB. A successful walk
  sets A in both entries and D in the PTE on a write, through a mark list
  that `&self` loads add and `settle` writes; a faulting walk sets nothing.
  CPL 3 faults on supervisor pages and read-only writes; CPL 0-2 may write
  read-only pages (no WP on the 386).
- New ExecError::PageFault{eip,address,error_code} (trace code 13,
  vector 14). AccessFault::error maps bus and page faults in both
  backends. CR2 and #PF delivery are increment 4; a #PF stops the run.
- Both backends call ram.set_paging(machine.ram_paging()) before and after
  each instruction.

Local Linux: 619 Rust tests pass, 1 ignored (5 new in paging.rs; two CR0
tests now use a reserved bit instead of PG). The generated-backend suite has
272 cases (1 new: pm_paging). test386 now passes POST 08h and 09h and stops
at POST 20h on IRET in protected mode (increment 4). SingleStepTests/80386
was not rerun (real mode never sets PG).
Next: increment 4, protected-mode exceptions and interrupts through the IDT.

# Protected mode, part 2: LDTR, TR and the descriptor queries — 8 November 2026

Protected-mode plan increment 2, second part (#116 was the first part).
- SegmentState and Image hold LDTR and TR (`ldt_tr`: selector, base, limit,
  type); traces include them. TI=1 selectors in segment loads read the LDT.
- LLDT/LTR (CPL 0, protected mode): SegmentState::load_system checks the GDT
  entry (LDT type 2; available TSS type 1 or 9), #GP(selector) or #NP; LTR
  stages the TSS busy bit. SLDT/STR at any level; r32 gets zero-extension.
- SGDT/SIDT in any mode: limit word, then all 32 base bits (Bochs; Intel
  leaves the top byte undefined with o16). SMSW r32 writes all of CR0.
- LAR, LSL, VERR, VERW: new tokens read_descriptor (raw bv64 plus found) and
  read_cpl; the type and privilege rules are PIL (descriptor_rights.pil and
  one file each). ARPL is plain PIL. The 0F00 group, LAR, LSL and ARPL stay
  refused in real mode (#UD there); require_protected_mode guards them.
- Not yet: #GP(0) above CPL 0 for LLDT/LTR (they stop), gates, task switches.

- Host-CPU oracle (Tony's choice): ROL/ROR OF for counts above 1 is no
  longer compared with the host CPU. Intel leaves it undefined and runners
  differ (some keep the old OF), so host_cpu_alu failed on some runners
  since 55376c9. PIL still defines it by the 386EX rule; SST checks it.

Local Linux: 614 Rust tests pass, 1 ignored (7 new in system_registers.rs; one
older SMSW boundary test changed, because 0F 01 00 and 66 0F 01 E0 now
decode). The generated-backend suite has 271 cases (2 new: pm_system,
pm_ltr_busy). SingleStepTests/80386 has no 0F00-0F03 or 63h real-mode files,
so it was not rerun. test386 still stops at POST 08h (PE and PG together).
Next: increment 3, paging.

# PIC reinitialization (ICW1-ICW4) for CWSDPMI — 8 November 2026

Tony's DOS benchmark menu (driveD\dosbench, option e, Quake timedemo
640x480) stopped with "PIC initialization command 11h is not modelled" at
25B5:11F6. That is CWSDPMI, Quake's DPMI host, moving the master PIC's
vector base before it switches to protected mode (ICW1 11h, ICW2 base,
ICW3 04h, ICW4 01h).
- src/dos_pic.rs now takes the 8259A initialization sequence for the AT
  wiring: ICW1 with edge triggering, cascade mode and ICW4; ICW2 sets the
  vector base (low three bits ignored); ICW3 must be 04h on the master and
  ID 2 on the slave; ICW4 is 8086 mode, with or without automatic EOI. ICW1
  clears the mask, IRR and ISR and sets reads back to the IRR. Level
  triggering, single mode, other cascade wiring, buffered mode, special
  fully nested mode and an OCW to port 20h halfway through the sequence
  still stop. No IRQ is taken until the sequence ends.
- IRQ0 and IRQ1 go through the master's base (INT 08h/09h after the BIOS).
  Moved elsewhere, they enter a program's handler at the new vector; if
  that vector has no program handler, the IRQ stops the run (Dine's BIOS
  timer and keyboard work stays behind INT 08h/09h only). Automatic EOI
  leaves nothing in service.
- Next blocker for Quake (local run, Tony's QUAKE.EXE and CWSDPMI.EXE from
  driveD, FD14LITE.img SHA256 f539d456... FreeCOM /C): MOV CR0,EAX with
  EAX=11h (PE=1) at 25B5:2B01 after 76,324 steps, followed by a far JMP to
  selector 18h. That is CWSDPMI entering protected mode, which is protected
  mode plan PR 2 and later (descriptor tables, protected-mode segment
  loads); after that Quake also needs the x87 FPU.

Local Linux: 602 Rust tests pass (4 new); host_cpu_alu fails on this cloud
host with and without the change (a rotate known-answer on this CPU).

# Protected mode, part 1: the PE switch and GDT descriptor loads — 8 November 2026

Protected-mode plan increment 2, first part (Tony agreed to start PR 2).
- MOV CR0 and LMSW can set PE; MOV CR0 can clear it. PG still stops with
  UnsupportedControl. Every cache stays as it was across the switch.
- SegmentState::load_segment (src/address.rs, shared by both backends):
  real-mode loads change only the base, so protected-mode limits survive
  ("unreal mode"); protected-mode loads read the GDT entry, check type,
  present, RPL/CPL/DPL as the 386 does, and stage the accessed-bit store.
  Faults: #GP(selector), #NP (vector 11), #SS(selector), null SS/CS #GP(0).
  TI=1 selectors fault (no LDT yet).
- MOV/POP Sreg, LDS/LES/LSS/LFS/LGS and far JMP/CALL/RETF work at CPL 0.
  Gates, TSS descriptors and returns to an outer level stop (InvalidContext).
- SegmentAccess::Code now has conforming, big (D bit) and dpl. CPL is the CS
  cache's DPL. A D-bit CS defaults to 32-bit operands and addresses.
- New PIL token require_ring0 (CLI/STI/PUSHF/POPF/LGDT/LIDT/far transfers);
  IRET and INT stay real-mode only until increment 4.

Local Linux: 602 of 603 Rust tests pass (4 new in protected_mode.rs, 12
older tests updated). The one failure, host_cpu_alu, also fails on dev at
55376c9 (rotate OF for counts above 1 against this host's CPU). The
generated-backend suite has 269 cases (2 new: pm_far_jump, pm_ss_gp).
SingleStepTests/80386 run 08: pass 1,621,228 (the rise from 1,600,071 comes
from dev's rotate OF change), same 130 failures, 0 disagreements. test386
still stops at POST 08h (PE and PG together), as planned.
Next (part 2): LLDT/SLDT, LTR/STR, SGDT/SIDT, LAR, LSL, VERR, VERW, ARPL,
SMSW r32.

# Far pointers that wrap, and branches into their own bytes — 8 November 2026

Tony chose the smaller SingleStepTests/80386 leftovers next.
- Far pointers: LES, LDS, LSS, LFS, LGS and CALL/JMP FAR m16:16 or m16:32
  check each field on its own. The selector offset wraps at the address
  size, as the 386 does: a 16-bit EA of FFFEh reads the offset word there
  and the selector from 0000h. A field that itself crosses FFFFh still
  raises #GP or #SS (isa/i386/les.pil, far_pointer in src/guest.rs).
- SingleStepTests runner: when an instruction branches into its own bytes
  (JO rel32 to EIP+1, RET imm16 returning to itself), it runs on to the
  suite's HLT, as the hardware did. A fall-through stops there, because the
  HLT was already prefetched even when a REP STOS overwrote it.
- Not changed: 9 byte IDIVs where the 386EX returns AL=80h and
  AH=(AX+80h*divisor) mod 256 instead of #DE. Only 4 distinct inputs show
  it (quotients -278 to -358); quotients of -193 and -371 still fault, so
  the rule is not clear.

Local Linux: 597 Rust tests pass (1 new). SingleStepTests/80386 run 07
(local): pass 1,600,052 -> 1,600,071, 0 disagreements in 2,330 generated
programs. Left: 112 writes before faults, 9 byte IDIVs, 6 port reads
(1Fh and 21h on the 386EX), 3 POPA/POPAD register writes before #SS.

# Ports, INS/OUTS and store forwarding from feat/bound-enter-io — 8 November 2026

Tony chose to merge #112 first and then port what only his
feat/bound-enter-io branch had.
- Ports with no device form an open bus: IN reads FFh, FFFFh or FFFFFFFFh,
  and OUT goes nowhere (isa/i386/in_open_bus.pil, out_open_bus.pil).
- INS and OUTS are new (isa/i386/ins.pil, outs.pil), and F2 or F3 repeats
  them.
- Port E9h in a monitor-sized image stays the debugger's mock serial port.
- Dine still answers its own unprefixed IN/OUT before the decoder runs. A
  port access that gets past that (a prefixed IN/OUT, INS or OUTS) now
  stops as a service the session does not model, instead of reading the
  open bus.
- Store forwarding: a `load_segment` after a staged store reads the staged
  bytes (Ram::load_staged). ENTER now reads each frame pointer after the
  earlier pushes, as the 386 does, so chains that overlap the new frame
  match.
- The SingleStepTests runner now judges HLT (F4) cases.
- Not ported: rotate OF for counts above 1. Intel documents it as
  undefined, and this host's CPU disagrees with the 386EX value, so the
  host-CPU oracle failed.

Local Linux: 596 Rust tests pass (3 new); the generated-backend suite has
267 cases (2 new: port_io, enter_overlap). SingleStepTests/80386 run 06
(local): pass 1,582,234 -> 1,600,052; nothing is left undecoded; 0
disagreements in 2,306 generated programs.

What still fails is listed in EXTERNAL_TEST_SUITES.md under run 06.

# Second real-mode SingleStepTests fix set — 7 November 2026

Continues Tony's priority on real-mode SingleStepTests/80386 fixes.
- 16-bit SHLD/SHRD counts 17-31 shift the source in again, as the 386 does
  (48-bit dst:src:src and src:src:dst).
- Stack slots wrap at 64 KiB one by one: IRET/IRETD, RETF and POPA/POPAD at
  SP=FFFCh or FFFEh read across 0000h. A single slot that crosses the limit
  (SP=FFFFh, or a dword at FFFDh) still raises #SS.
- POP Sreg with o32 reads only the selector word, so SP=FFFEh does not
  fault.
- POPAD on a 16-bit stack takes the upper half of ESP from the skipped ESP
  slot.
- F2 with STOS/LODS repeats like F3. New: FWAIT (no-op; with CR0.TS and MP
  set it stops, because #NM is not modelled), CLTS, SALC (D6h), and BOUND
  with #BR (vector 5; raise_unless now takes 0 or 5).
- ENTER takes nesting levels 1-31. PIL programs may now stage up to 33
  stores: eight live on the stack, the rest spill to a Vec, and the
  generated code sizes its array per program. A 32-bit ENTER on a 16-bit
  stack writes all of EBP.
- Unit tests now use 63h (ARPL, #UD in real mode) as their unsupported
  opcode.

Local Linux: 587 Rust tests pass, 8 of them new. The generated-backend
suite has 265 cases, 7 of them new. SingleStepTests/80386 run 05 (local):
pass 1,555,403 -> 1,582,234, with 0 disagreements across 2,274 generated
programs. Tony's own Windows run on #107 matched run 04 exactly (1,555,403).

Not yet:
- IN/OUT ports and INS/OUTS (about 14,000 cases; the suite expects an open
  bus reading FFh). These need a port bus shared with Dine.
- Writes the 386 makes before a fault (POPA at an odd SP, ENTER).
- ENTER chains that overlap the new pushes: PIL reads before it stages, so
  33 cases fail.

# GW-BASIC keyboard IRQ1, decode cache and VGA registers — 7 November 2026

Tony ran his GW-BASIC (own copy, not in the repo) with CUBE2.BAS and cube.bas
in the Dine terminal: slow, Ctrl+Break and Esc did nothing, and SCREEN 9
stopped on a VGA register write.

- Speed: the decode cache held 256 instructions and emptied itself when full.
  GW-BASIC's interpreter, floating point and LINE code run about 4,100
  distinct instructions in a steady loop, so nearly every step recompiled PIL.
  CAPACITY is now 8,192 (about 49 MB resident for GW-BASIC). Local Linux
  release, 30M steps of CUBE2 in SCREEN 2: 157 s before, 6 s after.
- Keyboard IRQ1 (src/dos_keyboard.rs): GW-BASIC hooks INT 09h, reads port
  60h and 0040:0017 itself, and chains other keys through INT EFh to the
  vector it saved. While a program's INT 09h handler is reachable, session
  keys arrive as scan codes in port 60h (64h bit 0 full) and IRQ1 between
  instructions with IF=1, unmasked and nothing of equal or higher priority in
  service. INT 09h is now one of the answered vectors (entry F000:F01B): the
  BIOS handler stores the key's BIOS word, keeps the Ctrl/Shift/Alt bits on
  make/break codes, and sends EOI. A blocking INT 16h or DOS read takes a
  waiting code even with IF=0, as the BIOS's own STI would.
- Ctrl+Break arrives as the XT codes Ctrl+Scroll Lock (1Dh first if Ctrl is
  not already held, 46h, C6h, 9Dh). The BIOS handler empties the ring, stores
  0000h and sets 0040:0071 bit 7; a program INT 1Bh handler now runs from a
  BIOS wrapper (PUSH AX, INT 1Bh, EOI, POP AX, IRET) instead of refusing.
  GW-BASIC shows "Break in 420" / "Ok", and SYSTEM typed at Ok exits.
- VGA controllers outside the planar modes (dos_vga::Controllers): ports
  3C4h/3C5h and 3CEh/3CFh keep map mask, set/reset, compare, rotate, read
  map, write mode and bit mask values, as GW-BASIC programs them in text mode
  before SCREEN 9. Video memory keeps the mode's layout until the next mode
  set, which reloads standard values. Memory mode, miscellaneous, shift and
  256-colour bit changes stay refused. cube.bas now draws in mode 10h.
- Terminal: a refused key or break used to stay at the head of the key queue
  forever, holding back every later key; it is now dropped and shown on the
  status line (a full keyboard still waits).
- Not changed: the terminal already shows 200-line modes at 4:3; CUBE2's tall
  cube comes from its own FOV, written for 350 lines.

Not modelled: E0h-prefixed AT codes, typematic repeat, LEDs, keyboard
commands, 0040:0096/0097, scan-code translation for codes that arrive with no
BIOS word. After Ctrl+Break in SCREEN 9, GW-BASIC's cursor (character FFh)
stops the run: 350/480-line modes still draw 80h-FFh only from an INT 1Fh
table, because the original font has 00h-7Fh only.

Local Linux: 581 Rust tests (6 new keyboard tests), 42 GUI tests; 585 after merging dev with #107. FD14LITE.img
(SHA256 f539d456...) probe at 10,000 steps unchanged: 151/156, 53 exits, same
STOP lines. GWBASIC.EXE SHA256 e1e9fe30...b6b43aeaf3 (Tony's copy).
CUBE2.BAS in Tony's driveD had two CR bytes inserted before LF bytes (a CRLF
conversion), giving "Syntax error in 18243".

# Real-mode decoder forms from SingleStepTests — 7 November 2026

Tony made real-mode fixes found by SingleStepTests/80386 the priority ahead
of protected-mode PR 2. The decoder now accepts repeated and multiple
prefixes (last segment override and last repeat prefix win, 15-byte limit
kept), opcode 82h as the 80h alias, F6/F7 /1 as TEST, shift /6 as SAL (SHL),
and SETcc with any reg field. BSF and BSR are new PIL descriptions
(isa/i386/bsf.pil, bsr.pil: binary search; a zero source sets ZF and leaves
the destination; CF, OF, SF, AF, PF undefined). BT/BTS/BTR/BTC with a
register offset now take a memory bit string: the signed offset selects the
word or dword at EA+(offset>>4)*2 or EA+(offset>>5)*4, wrapped to the address
size. LOCK is accepted on read-modify-write memory destinations (00-31h ALU
r/m,reg forms, 80-83h except /7, F6/F7 /2 /3, FE/FF /0 /1, 0F AB/B3/BB, 0F BA
/5-/7) and refused elsewhere. The SingleStepTests generated runner embeds
src/vga_planar.rs again.

Local Linux: 579 Rust tests pass (4 new: prefixes and aliases, BSF/BSR,
bit-string memory, LOCK; 10 older tests no longer expect these forms to be
refused). SingleStepTests/80386 run 04 (local): pass 1,351,553 -> 1,555,403,
0 generated-backend disagreements in 2,265 programs. Still open: BOUND,
INS/OUTS and IN/OUT ports, ENTER nesting, 16-bit SHLD/SHRD counts above 16,
16-bit stack wrap at SP=FFFFh, POPAD with a 16-bit stack.

# Real-mode exception delivery — 7 November 2026

Protected-mode plan increment 1 (docs/development/PROTECTED_MODE_PLAN.md).
src/interrupt.rs: IDTR-based real-mode delivery (reset IDTR 03FFh/0), shared
with Dine's INT n. #DE via new PIL `raise_unless P 0` (DIV/IDIV/AAM;
ExecError::Exception, trace code 12), #GP/#SS to 0Dh/0Ch, INT n/INT3/INTO
decoded as Operation::Interrupt. No handler installed: Dine stops as before.
SST80386 local: pass 1,188,711 -> 1,351,553, no undelivered exception cases.
test386 still 00h-06h, stops at 08h (PE+PG). Not modelled: #DB, #DF, PM/V86.

# EGA/VGA planar modes and VGA BIOS identity — 7 November 2026

Tony chose a colour VGA BIOS identity (decision card). src/vga_planar.rs
holds the four planes and is Ram's only MMIO window, at A0000h while a
planar mode is set. It covers latches, write modes 0-3, read modes 0/1 and
the map mask, and both backends embed it. src/dos_planar.rs: modes
0D/0E/10/12, ports 3C0/3C4/3CE, AH10 palette/DAC, AX1130, AH12 BL10, AH1A.
MANDVGA.COM and tests/integration/verify_mandel_vga.py check 296,960 pixels.
Local Linux: 554 Rust tests, 41 GUI tests. Probe at 10,000 steps:
151/156, 53 exits unchanged; IDLEDPMS now passes its EGA check.

# Graphics-mode text and CGA Mandelbrot — 7 November 2026

Goal 1 step 5. src/dos_graphics_text.rs (separate module, Tony's request):
modes 4/5/6/13h draw BIOS/DOS text as 8x8 glyphs into the framebuffer, from
an original ROM font at F000:FA6E (src/dos_font8x8.txt) and INT 1Fh for
80h-FFh (stops when INT 1Fh is 0). AH0E/09/0A/08/06/07 in graphics, DOS
output colour 7 (FreeDOS INT 29h BX=0007h), mode 5, BDA 0465h. New
programs/dos/MANDCGA.COM (8086, mode 4, P palette, key exits). Local Linux:
544 Rust, 40 GUI tests; tests/integration/verify_mandel_cga.py checks 61,440 pixels.
No probe rerun, no EGA/VGA planar modes or SVGA.

# 4DOS 8.00 under Dine — 2 November 2026

Tony asked whether 4DOS runs. 4dos800.zip (SHA256 732915f4...a4d5f, Tony's
copy; not on FD14LITE.img, not in repo/CI) now reaches its prompt in
--dos-session: DIR, TIMER (hundredths from the host clock), %_time, batch
files, external programs, EXIT back to FreeCOM. Added: program interrupt
handlers through the IVT (answered vectors point at INT n/IRET entries at
F000:F000+3n; chaining back to an entry returns the service's status flags),
PIT channel 0 latch/read, BIOS tick at 0040:006C with the host clock and IF=1,
AAA/AAS/AAM/AAD in PIL, NUL device, AX=4452h/6601h/4409h, AH2B invalid dates,
AH50, INT 28h/2Ah IRET, more INT 2Fh not-installed checks. Local Linux: 441
Rust tests, SST80386 37/3F/D4/D5 all pass except exception delivery,
DOSBox-X 548/548. Probe exits 71 -> 72. No IRQs beyond the timer tick, no
exception delivery, no EMS/XMS.

# PIL 0.34.0-alpha.1

- Add bounded DOS INT21/AH02 character output. Preserve flags and registers
  except AL; return the emitted byte, or20h for a tab. Expand tabs to the next
  eight-column stop derived from captured output. Check the entire expansion
  against the16KiB cap before changing output or AL. No keyboard/break checks,
  redirection, text-screen model or BIOS services are added.
- Add INT21/AX3700 switch-character query: AL=0, DL='/', preserving upper
  register bits and flags. This fixed DOS6.22 compatibility profile rejects
  unsupported AH37 subfunctions instead of claiming a mutable DOS setting.
- Add real-mode LES C4 r16,m16:16 and r32,m16:32 through shared PIL. Address
  and operand sizes are independent. Check the full pointer span and read both
  fields through the incoming source segment before committing the GPR and ES
  selector/cache. Read or segment faults preserve CPU, RAM and machine markers.
  Protected/V86 loads and LDS/LFS/LGS/LSS remain separate.
- Report headers now identify the runtime version and per-program step budget.
  Nine new expected-state tests and14 backend cases. Windows/Linux CI40624671136
  passed328 Rust tests,199 full-state cases (7,330,906 matching trace bytes),
  standalone runtime/native packages and full256x256 Mandelbrot comparisons.
- Targets the user's100000-step v0.33 report: AH02(20), AH37(16), LES(6).
  No new full FreeDOS-image, ARM or legacy real-mode hardware run is claimed.

# PIL 0.33.0-alpha.1

- Add DOS INT21/AH25 and AH35 using the physical RAM interrupt-vector table.
  AH25 stores DS:DX; AH35 returns ES:BX and updates the ES cache. Preserve flags
  and upper register halves. Check the complete four-byte access before effects.
  Initial vectors are zero; no kernel handlers or CPU interrupt delivery added.
- Add ordinary-RAM memory XCHG86/87 at8/16/32 bits through shared PIL tokens.
  Address and source use incoming registers, including overlapping BX/BH and
  ESP addressing. Segment/address sizes remain independent. Faults commit no
  RAM/register/retirement effects. Explicit LOCK is accepted for memory XCHG;
  register LOCK and other LOCK instructions remain rejected. The transaction
  is indivisible in the single-executor RAM model; no MMIO/DMA/bus simulation.
- Add seven expected-state tests and ten interpreter/generated backend cases.
  Hosted Windows/Linux CI40621030314 passed319 Rust tests,185 full-state cases
  (7,224,306 matching trace bytes), standalone runtime/native-package checks and
  full256x256 Mandelbrot comparisons on both hosts.
- This increment targets the reported AH35 blockers (26 programs), FreeCom AH25
  and GREP memory XCHG. No new full FreeDOS-image, ARM or legacy hardware run.
  The separate v0.32 10000-step report exhausts FreeCom's budget before far CALL;
  it must not be compared directly with the earlier100000-step measurements.

# Real-mode far CALL verified — 27 October 2026

Version 0.32 implements immediate 9A and memory FF /3 at 16/32 operand widths,
independent pointer addressing and SS sizes. Shared PIL now permits at most two
ordered staged RAM writes. Loads precede staging; both writes and all branch/
binding checks precede commit. Pointer aliases and second-slot faults are tested.

Local Windows: 312 tests passed; 175 full-state cases matched 7,147,554 trace
bytes. Standalone 110-file runtime built and passed debugger, generated-Rust,
DOS hello and ZIP checks. Hosted Windows/Linux CI 40590192023 passed on code
commit fd1441eb12c1c7f496fa3a742a2fa16c2a2ca23f, including native packages and full Mandelbrot checks.

Actual FD14LITE.img (SHA256 f539d456b792594bc3ca59d4e0f4c23d4f1fee73370c1390b2da245400718d36),
budget 100000: all 16 FreeCom FF /3 blockers reach DOS AH=25. GREP passes 9A and
reaches memory XCHG 87. Missing-encoding programs 21 -> 5: 2 0FBB, 1 0F01, 1 60,
1 87. Imports 151/156, exits 6. No third-party image/program files uploaded.

This is ordinary real-mode support: protected/V86 calls, gates/tasks and
exception/shutdown delivery remain separate. Wide CS padding is deterministically
zero, consistent with existing segment PUSH; no new legacy hardware padding
evidence is claimed. Frames are contiguous as required by the current RETF
profile; split-frame wrap is rejected. No new legacy real-mode/ARM execution.
Keep full development on dev and strict runtime/main delivery PRs. User
authorizes uploads and reviews/merges delivery PRs.

# Memory PUSH verified — 27 October 2026

Version 0.31.0-alpha.1 adds FF /6 m16/m32 through existing shared PIL effects.
Source EA sees old ESP; only the stack write uses SS after decrementing SP/ESP.
Operand, address and SS widths remain independent; faults commit no effects.

Local Windows: 303 tests passed; 160 full-state backend cases matched
6,951,410 trace bytes. The standalone 109-file export built and passed launch,
generated Rust, debugger, DOS hello and ZIP list/probe/extract checks.
Hosted Windows/Linux CI 40587290825 passed on code commit 5eb100818cc0b244f91dfccb6bf3046ae52bf143.
No new legacy real-mode hardware vectors or ARM execution are claimed.

Actual local FD14LITE.img, budget 100000: all sixteen FreeCom variants advanced
from FF 74 14 (PUSH /6) to FF 1E 1F 02 (far CALL /3), twelve bytes later.
PUSH retirements rose 796 -> 812. Imports remain 151/156 and exits remain six.
The first unsupported opcode counts remain 16 FF, 2 0FBB, 1 0F01, 1 60, 1 9A.
Read detailed group extensions and CS:IP; unchanged FF totals hide this progress.
The disk image and third-party program files stay outside the repository.

Keep development on dev and strict runtime delivery PRs against main. User
standing authorization covers project uploads; user reviews/merges deliveries.

# Memory POP, MSW and DOS version increment — 27 October 2026

Based on dev 28bf3088 (RETF) and the user's v0.29 corpus summary.
Adds 8F /0 memory POP with post-pop ESP address evaluation, explicit MSW/SMSW
word forms, and DOS AH=30 through PSP:0040 with a declared 6.22 shim profile.

Windows/Linux CI 40582461490 verifies code commit
a0d578c4347fa4f182e4e93c53f12d7405e70580: 297 Rust tests per host,
149 interpreter/generated full-state cases and 6,870,394 matching trace bytes.
Standalone runtime export, package and full Mandelbrot checks passed.
Local execution was unavailable because the host rejected its sandbox path;
these results come from hosted CI.

SP-wrap/ESP addressing is rejected where behavior is processor-family-specific.
SMSW r32 and CR0 writes remain separate work. No full FreeDOS image or new
legacy real-mode hardware/ARM execution is claimed. Existing modern-host native
overlap checks do not independently verify the newly added forms.

User standing authorization covers project uploads. Keep development on dev
and runtime deliveries as separate main PRs; merging remains the user's action.

# Standing GitHub authorization — 27 October 2026

User explicitly confirmed: "Kyllä voit laittaa aina repoon" (you may always
put it in the repository). This is standing authorization to upload pil_proof
source,tests,documentation and runtime deliveries to pyTony/PIL-Processor-Instruction-Language,including
future implementation increments. Do not ask for repeat conversational upload
approval. Preserve dev/runtime separation; PR merges remain the user's action.

# RETF real-mode increment — 27 October 2026

Based on dev1195a351 (0.28alpha.2,Windows/Linux CI40570140583).
Adds CB/CA RETF16/32 via shared PIL far_branch and check_segment effects.
CS/IP/SP commit together after both slots are checked/read;SS size is
independent,cleanup unsigned bytes,flags/markers preserved. New CS uses ordinary
real-mode caches and limitFFFFh. Protected/V86 returns are rejected.
Image fetch bounds retain their initial physical anchor across CS aliases;
generated dispatch/next-IP/limits use physical instruction identity and live
logical flow. Byte guards and bounded imported windows remain enforced.

Local Windows:285 tests passed,135 full-state backend cases (6,743,574 matching trace bytes). Original tests
cover sizes,selectors,padding,cleanup,wrap,readonly reads,SS/RAM/target faults,
mode rejection,CS-alias execution and original DOS process exit after RETF.
Standalone106-file runtime and unpacked Windows native-package checks passed.
Full256x256 Mandelbrot matched65,536 pixels and256 state checkpoints.
No new external real-mode hardware vectors/ARM execution/full FreeDOS rerun.
User 0.28alpha.2 report at100000 steps:151/156 imports,6 exits;31 CB blockers,
1SMSW group and1memory POP. This is user-reported evidence from the pasted
summary,not a locally analyzed whole report. RETF may expose further loaded-
window/service/encoding stops;do not claim31 new successful applications.

# Real-mode CS writes — 27 October 2026

Based on upstream dev15fb5b12 (0.28 comparison strings and memory SETcc).
Ordinary monitor and DOS CS caches now retain SegmentCache::real_mode data
permissions instead of being mislabeled protected Code caches. Generic protected
Code permission checks are unchanged. Segment limits, RAM write protection and
loaded-image fetch boundaries remain enforced. The interpreter invalidates
modified cached instructions on reuse; generated fixed images retain code guards.

Local Windows x86-64:277 Rust tests passed (16.64s),121 full-state backend cases
matched6,594,404 trace bytes. COM and MZ original fixtures modify a later INC AX
to INC CX and execute it; a separate cache fixture primes that instruction first.
Additional SETcc tests cover all16 predicates,mixed flags,BP/SS,FS,SIB,ignored66,
exact byte writes,readonly and truncated/invalid forms. Existing native hardware
oracle ran with the suite; it does not independently verify new CS semantics.
Standalone105-file runtime build, scripts, generated comparison, COM/MZ hello
and ZIP list/probe/extract checks passed locally. No new ARM run or full FD14LITE.img rerun:local image materialization was blocked
by network access. Prior corpus measurements remain upstream evidence only.

# Comparison strings and memory SETcc verified — 27 October 2026

Windows/Linux CI40562311100 passed on d7697f8994a41096070073d2ea64e7526c554cd0:
273 tests per host,118 full-state backend cases (6,577,356 trace bytes),existing
340,920 native overlap cases,full256x256 Mandelbrot and standalone105-file
runtime source/native-package checks. Eight new expected-state tests cover
comparison flags across widths,address sizes,DF,source/ES rules,zero count,
new-ZF termination,count exhaustion,entry-flag recovery/fault retry,all16 memory
SETcc conditions,readonly stores and bounded REP budgets. No new hardware-oracle
or ARM run is claimed.

CMPS/SCAS8/16/32 use shared subtraction flags and pointer effects. REPE/F3 and
REPNE/F2 evaluate new ZF after each bounded element. Generic checkpoint_flags
remembers entry EIP/EFLAGS/undefined metadata across partial resumes;execution
faults restore entry flags while retaining prior pointer/count progress. Full
retirement clears checkpoint state. It is included in machine traces and the
interpreter/generated wrappers share the same lifecycle. SETcc memory uses
existing select/store effects,including zero stores and fault checks.

Memory PUSH/POP needs post-increment ESP effective-address semantics and remains
separate;SMSW needs explicit machine-status state. Interrupt/exception delivery,
full prefix/mode audit and copied-code/CS-write model work remain. Version0.28
follow-up changes only versions/docs/evidence relative to the tested code.

# LEAVE and bounded DOS memory verified — 27 October 2026

Windows/Linux CI40536350302 passed on 4256a139aca4a21b997483a967de25de7860984c:
265 tests per host,103 full-state backend cases (6,089,907 trace bytes),existing
340,920 native overlap cases,full256x256 Mandelbrot and standalone103-file
runtime source/native-package checks. Thirteen new expected-state tests cover
frame sizes/base/limits/readonly reads and faults,MCB headers,PSP extent,first-fit
allocation,reuse/coalescing,zero/exact sizes,error results,failed growth and
all-or-none MCB permission checks. No new hardware-oracle or ARM run claimed.

LEAVE uses shared PIL effects;generated dispatch now considers named SP writes
when selecting alternative SS sizes,including LEAVE after a real-mode SS load.
ENTER remains separate. DOS48/49/4A use a bounded single-process first-fit MCB
arena with visible M/Z,owner/size fields and CF/AX/BX results. Resize failure
can grow to the maximum contiguous size,as documented for DOS2..6. Free keeps
bytes and delays coalescing until allocate/resize. Direct chain edits are
rejected rather than overwritten. Physical640KiB RAM and current PSP allocation
extent are distinct; instruction fetch windows remain bounded as before.
The source audit corrected original PSP:0002 retention and successful4A AX=ES
before the final verification run. These are checked against FreeDOS handler
commit d6791add2043c9d7b584d840a8ffaf8829fd2bdc,not assumed from field names.
No UMB,strategy,EXEC/TSR,environment allocator,interrupt delivery or full DOS
kernel is claimed. Version0.27 follow-up changes only versions/docs/evidence.

# Real-mode flags and counter branches verified — 27 October 2026

Windows/Linux CI40527735310 passed on 0e673f4f6db3b368bc37145803e53fca4f28f827:
252 tests per host,96 full-state backend cases (6,026,172 trace bytes),existing
340,920 native overlap cases,full256x256 Mandelbrot and standalone101-file
runtime source/native-package checks. New expected-state tests check visible
386 FLAGS bits,reserved/RF/VM handling,independent operand/SS sizes,precise stack
faults,mode rejection,JCXZ count/target sizes,limits and STI delay through REP
fault/retry. No new hardware oracle or ARM run is claimed.

FA/FB CLI/STI and9C/9D PUSHF/POPF16/32 are a real-mode subset;protected/V86
contexts are explicitly rejected. STI delay is separate from SS shadow and
included in full traces. IF-clear to IF-set creates delay;consecutive STI does
not extend it. Full PIL/monitor-I/O/DOS-bridge retirement advances shadows;
partial REP and faults preserve them. No interrupt/exception/NMI delivery or
legacy stack-shutdown behavior is claimed. JCXZ/JECXZ uses address size for the
counter and operand size for target wrapping,with flags/count untouched.
The0.26 follow-up changes only versions/docs/evidence after verification.

# Near CALL/RET and REP movement verified — 27 October 2026

Windows/Linux CI40511872914 passed on b0ab7c8159ac107895161cb0bfe331e5fef6d728:
243 tests per host,84 full-state backend cases (5,816,602 trace bytes),existing
340,920 native overlap cases,full256x256 Mandelbrot and standalone96-file runtime
source/native-package checks. These new instructions have independent expected-
state tests and interpreter/generated-Rust comparisons;no new hardware-oracle or
ARM run is claimed. The first run passed242 tests and failed only an old test
that expected CALL AX unsupported;it now checks the invalid far-register form.

Near E8/FF2 CALL and C3/C2 RET use shared per-access segment effects,independent
operand/SS sizes,pre-write target snapshots and transactional stack faults.
MOVS/STOS/LODS8/16/32 support both address sizes,DF and source overrides/fixed ES.
F3 REP commits one element per execution step;zero count avoids data accesses,
fault retry retains prior progress,and SS shadow retires only at completion.
DOS budgets include element steps;completed instructions count full retirements.
No far calls,CMPS/SCAS/F2,external interrupt delivery or compiled changed-code
fallback is claimed. Memory PUSH/POP and broader mode/prefix audits remain.
The0.25 follow-up changes only versions/docs/evidence after verification.

# Additional MOV forms verified — 27 October 2026

Windows/Linux CI40500511068 passed ate74c95100ee5fff346b229a2c4cf45643ad25922:
235 tests per host,67 full-state backend cases (5,417,290 trace bytes),existing
340,920 native overlap cases,full256x256 Mandelbrot and standalone91-file source/
native-package checks. A0..A3 and C6/C7 use existing PIL load/store/constant/write
semantics;no instruction-specific backend operations were added. Operand/address
sizes,high bytes,SS defaults,SIB/overrides,readonly/boundary/fetch faults checked.
The first run's only failure was a test fixture using a>64KiB offset with a64KiB
cache;the fixture now supplies a larger cache and separately checks rejection.

Normal-build warnings fixed:remove unused mut;gate legacy segmented wrapper and
empty-state trace record helper as test-only. No new hardware oracle/ARM run is
claimed. The0.24 follow-up changes only versions/docs/evidence after verification.
Next remains independent per-access contexts,near CALL/RET and one-element
strings before restartable REP. Real-image evidence is recorded separately below.

# Real-mode segment transfers verified — 27 October 2026

Windows/Linux CI40498283191 passed at6b2f7d1ceceb57f73786f01d17b0e40d09cc740b:
231 tests per host,62 full-state backend cases (5,336,578 trace bytes),existing
340,920 native overlap cases,full256x256 Mandelbrot and standalone91-file source/
native-package checks. New trace sections compare selectors,caches,mode and SS
shadow after every instruction. No new segment hardware-oracle/ARM run claimed.

Local execution of the Linux CI artifact on unchangedFD14LITE.img imported151/156:
116 encoding stops,24 services,8 model faults,3 exits. JEMFBHLP and MOVEXBDA now
print their usage and exit0;VCHKBOX exits36. This proves usage paths,not drivers.
Counts:404MOV,82PUSH,31POP;segment MOV/POP first blockers are gone. The newly
reached SHARE CS-write fault is the same model limitation as the prior7 faults.
REP54,CALL18,moffs A0(17)/A3(3),STI16,PUSHF5,LODSB2,C7(1) remain first blockers.

PIL read_segment/write_segment and execute_machine share real-mode updates in
both backends. Segment POP uses old SS/stack width;SS load records boundary
inhibition until successful following retirement. External interrupt/NMI/debug
and protected loads remain unsupported;MOVr32,Sreg is rejected pending legacy
upper-half policy. Memory PUSH/POP and per-access contexts remain next alongside
moffs/CALL/string priorities. Runtime0.23 is a version/docs-only follow-up to
the tested implementation;user reviews/merges delivery PR.

# Initial stack forms verified — 27 October 2026

Windows/Linux CI40487360431 passed at9189e64e7d18f9b0b87b55c6b2bba549c00a5236:
223 tests per host,56 backend cases (5,133,394 trace bytes),existing340,920 native
CPU overlap cases and full256x256 Mandelbrot checks. The stack checks include
independent full-state expectations for generated Rust,operand/SS-size matrices,
SP/ESP snapshot and POP alias ordering,precise RAM/SS/readonly faults and cache
identity. Native overlap counts do not include new legacy stack forms;no external
386 suite or new ARM run is claimed. Standalone90-file source/native package
checks passed. 0.22 delivery changes version/docs/evidence only after this run.

All general-register PUSH/POP (including FF/6 and8F/0 aliases),PUSH imm16/32/
sign-extended imm8 and PUSH ES/CS/SS/DS/FS/GS are admitted. Explicit visible
selectors live alongside caches in Image and are part of decode-cache identity.
The generic PIL foundation is snapshot read_gpr and ordered staged write_gpr;
it remains a precise RAM-only single-store model. Memory stack operands,
segment POP/MOV,CALL/RET,interrupt shadows and per-access contexts remain next.

# CLD/STD verified — 27 October 2026

Windows/Linux CI40476098533 passed at5ec02f081aa618da0d44e541bb6d73da677428b4:
215 tests per host,50 backend comparisons (5,008,114 trace bytes),98,304 independent
Python direction cases and existing340,920 native overlap cases. The separate
ABI-safe CLD/STD hardware test ran on both hosts. Full256x256 Mandelbrot and
standalone88-file source/native package checks passed. No new ARM run claimed.

0.21alpha.1 delivery follows this tested implementation; follow-up changes only
version/documentation/evidence. Stack addressing and ordered effects remain P0
before PUSH/POP. User reviews/merges runtime PR; project uploads authorized.

# Containers and actual FreeDOS image verified — 27 October 2026

Windows/Linux CI40470152015 atab63a6ec01b570bf29f5251e89f9f819b4fdba37
passed210 tests per host,independent FAT16/ZIP interoperability,standalone86-file
source/native ZIP list/probe/extract,existing49 backend cases(4,983,058 bytes),
340,920 native CPU cases and full256x256 Mandelbrot comparisons.

Compiled Linux artifact04914f4b read/extracted actualFD14LITE.img:2,147 files,
all688 original and1,459 package files byte-identical to independent Python.
Codec/container code is unchanged inab63a6ec. Correctedab63a6ec runtime directly
probed the actual image:208 occurrences->156 distinct;151 DOS imports,5LE
rejections;138encoding gaps,5services,7model faults,1successfulVCHKBOX exit.
Source image unchanged. The image was not uploaded toGitHub;only local runs.
Detailed measured blockers and next priorities:docs/development/FREEDOS_PROBE_RESULTS.md.

Prepare strict0.20alpha.1 runtime PR. This follow-up only records evidence/docs;
execution/export/package logic matches testedab63a6ec. No ARM run claimed.
User's extracted corpus and report are saved separately;do not add third-party
FreeDOS program/source packages to the git repo. All project uploads authorized;
user reviews/merges delivery PR. Chat placement in the PC project is unnecessary
for continuation:keep code/docs/handoff ondev and runtime projection onmain.

# Wrapped MZ entry correction from the FreeDOS corpus — 27 October 2026

The0.19 native CI runtime probed all156 unique extracted executables locally:
138 imported,125 missing encodings,5 service stops,7 faults,1 successful exit
(VCHKBOX),13 mouse-driver MZ entry rejections and5 expected LE rejections.
Inspection showed all13 mouse drivers use relativeCS=FFF0,IP=0100. Their
relocated physical entry is valid;MZCS/SS must wrap as16-bit additions before
entry/stack validation. Corrected this and the code-window start;added a
synthetic wrapped-segment hello regression. Expected210 tests now;CI pending.
The baseline first blockers were1E(30),FD(22),06(18),FB(16),0E/8E/E8/FC(8each),
8C(4),16/54/C7(1each);these are observed first blockers,not complete ISA usage.
Baseline was original0.19 code,not a pass of the new container reader.

# FAT16/ZIP container support — 27 October 2026

0.20alpha.1 adds original bounded FAT16 MBR/superfloppy reader and ZIP stored/
deflate reader with CRC32 and local/central checks. DEFLATE is original Rust
from RFC1951;no third-party codec/crate/runtime Python dependency. --dos-list
INPUT and --dos-extract INPUT NEW_DIRECTORY inspect/extract;--dos-probe and
REPLdosprobe expand executable candidates plus one ZIP package level and
remove byte-identical container duplicates. Inputs remain read-only;path,
chain,CRC,counts/size/depth and new-destination constraints are explicit.
Supported subset and omitted FAT12/FAT32/ISO/ZIP64/encryption are documented.

Expected209 Rust tests (9 new),existing49 backend/native cases unchanged.
New independent Python CLI script builds synthetic FAT16 plus streaming ZIPs
with data descriptors;tests verify source immutability,byte-equal extraction,
dedupe,overwrite/path rejection. Stored/fixed/dynamic/multiblock DEFLATE vectors
were independently generated with Pythonzlib.86 runtime-source files expected.
Local Python syntax/export/links checked;Rust/hosted execution pending CI.

User supplied32MiB FD14LITE.img was separately read/extracted with Python:
FAT16partitionLBA63;688 original files,65 package ZIPs;208 executable copies,
156 unique byte streams(58COM,93MZ,5LE). CRCs ofall65 archives passed.
ImageSHA256f539d456b792594bc3ca59d4e0f4c23d4f1fee73370c1390b2da245400718d36.
FreeDOS data and packages stay outside the git repo;only original synthetic
fixtures/source are committed. The extracted user bundle is separately saved.
No native Rust reading of the user's image is claimed before it is tested.

User authorizes all project uploads. Publish dev,complete Windows/Linux CI,
then strict runtime delivery PR frommain;user reviews/merges. Latest runtime
main includes0.19 plus the debug/release documentation correction.

# DOS probe verified — 27 October 2026

Windows/Linux CI40460972486 passed at11dd1caed36b786a447f4ff055be0bc073d8b700:
200 tests per host;independent CLI checks passed COM/MZ hello,relocated startup
blocker,bounded loop and overwrite refusal. Both standalone83-file source and
unpacked native delivery ran both original DOS hello examples to Exit0.
Existing49 backend cases still matched4,983,058 trace bytes;340,920 existing
native CPU cases passed per host. Full256x256 Mandelbrot comparison passed.
DOS probe is interpreter-only plus explicit host INT21/09,4C andINT20 bridges;
these results are not DOS/BIOS boot or general CPU interrupt verification.

InitialCI40460839517 failed only on a byte-literal cast syntax error in a new
test;fixed before the successful run. Execution code otherwise unchanged.
This follow-up changes evidence/docs only;tested loader/source matches11dd1cae.
Prepare separate0.19alpha.1 runtime PR frommain;user reviews/merges.
The report ranks first observed encoding blockers,not complete missing-ISA
percentages. Next useful family depends on the user's real COM/EXE corpus;
MOV segment registers,PUSH/POP,CALL/RET and further DOS services are likely
startup blockers but must be measured rather than assumed completed.

# DOS executable import/probe — 27 October 2026

0.19alpha.1 adds bounded COM and MZ/ZM EXE import,word relocations,min/max
allocation checks,minimal PSP,COM/MZ entry state,and a diagnostic interpreter
runner. --write-dos-hello com|exe PATH creates original fixtures;--dos-probe
[--steps N] PATH... reports first blockers and reached mix. REPL dosprobe
runs in isolation. DOS INT21/AH09,AH4C and INT20 are explicit host bridges,
not CPU INT/IRET or a DOS kernel. CPU gaps,service gaps,faults,boundaries and
budgets are separate;no unknown-byte skipping/static data scanning/coverage
percentage. An independent relocated-startup fixture stops on MOV DS,AX8E D8.

Expected200 Rust tests (12 new),existing49 backend cases and340,920 native
cases unchanged;DOS probing has no generated-Rust execution path yet.
Independent CLI script plus standalone/export/native-package hello checks added.
83 runtime files expected. Local Python syntax/export/Markdown checks passed;
Rust execution and hosted Windows/Linux checks are pending. No new native
DOS/386 hardware-oracle pass is claimed. No external executables/code imported.
Sources/limits/commands are in docs/DOS_PROBE.md.

PR21 merged:main3051f190 is0.18alpha.1. User phone Android/aarch64 reported
49 cases matching4,983,058 bytes includingbyte_flags7steps. Generated0.336038ms
(89,284,545guest ins/s),cached7.192ms(4,171,696/s),21.40x at10000/5.
Generated build23.544s excluded;nativeCPU baseline unavailable onARM as expected.
This is user-reported correctness/timing,not native386 validation orcycle data.

Publish dev and complete CI;prepare a strict runtime PR from currentmain.
User authorized project source/tests/docs/runtime uploads;user reviews/merges.

# LAHF/SAHF verified — 27 October 2026

Windows/Linux CI40446250754 passed atf2056e697e8d5dff5d5001ffb3f0176e7a8e64ab:
188 tests and340,920 native CPU cases per host,64 variants,40 known answers.
LAHF/SAHF hardware forms actually executed on both hosts. All49 backend
cases matched4,983,058 trace bytes. Python20,480 status-byte cases passed,
as did existing oracles,full256x256 Mandelbrot and standalone81-file source
builds/unpacked native packages. No ARM execution claimed for this increment.
Runtime now includes the current PIL reference and links the full docs overview.

Prepare a separate0.18alpha.1 delivery branch based on main;keep tests,CI and
history ondev. User reviews/merges. This follow-up only records evidence/docs;
execution source and export/package logic match testedf2056e69.
Next instruction candidates remain RCL/RCR (count/CF policy),direction flag
support and further P0 stack/ordered-effects work;do not claim them implemented.

# LAHF/SAHF increment — 27 October 2026

0.18.0-alpha.1 implements LAHF9F and SAHF9E with implicit AH bindings and
ordinary shared PIL tokens. LAHF forces byte bits1/3/5 to1/0/0 and preserves
flags/markers;SAHF writes five status flags,clears only their markers,and
preserves OF and registers. Prefix/fetch-fault and all-state emitted tests added.
Python20,480 independent cases passed locally. Expected188 Rust tests,49
backend cases,340,920 native cases/64 variants/40 harness checks when the
host CPUID LAHF/SAHF feature is available. Missing host feature skips and
reports only those native forms;guest support remains. CI execution pending.

Current reference docs/LANGUAGE.md and documentation map docs/README.md
were corrected/uploaded before this increment. Runtime export now includes
PIL_REFERENCE.md under docs;native packages include it at their root.
81-file runtime source expected. Source/native packages remain isolated.

PR20 merged;main4d6ca2b3 is0.17alpha.2. Prepare a separate0.18 runtime PR
only after Windows/Linux checks. All project uploads are user-authorized;
do not merge dev into main. User reviews/merges runtime delivery PRs.

User reported0.17alpha.2 source80162c46 passing332,728 hardware cases on
Windows/x86_64 AuthenticAMD CPUID1 EAX00a20f10,ECXfed8320b,EDX178bfbff,
rustc1.99.1. Fingerprint01164feba93c1f9c;selected test1 passed,183 filtered.
48 backend cases matched4,949,650 bytes. Generated median0.3087ms vs cached
interpreter3.537ms at10000 iterations/5 samples:11.46x. Generated compilation
5.686s excluded;correctness/timing evidence is user-reported,not386 cycles.

# CMC verified — 27 October 2026

Windows/Linux CI40443065185 passed at7bdfc1b0b27e87f9a897d9a3c66f86da3d2f3a2a:
184 tests and332,728 native CPU cases per host,62 encoding variants,36 known
answers. All48 backend cases matched4,949,650 trace bytes. Independent Python
rotate/carry327,728 and exchange131,216 cases passed. Full256x256 Mandelbrot,
standalone78-file runtime builds and unpacked packages passed on both hosts.
No ARM execution claimed for this increment. Incoming-CF diagnostic handling
is a concrete PIL policy,not symbolic uncertainty propagation.

Update existing runtime PR20 with0.17.0-alpha.2 (XCHG plus CMC),retaining a
strict runtime tree. Tests,CI and history remain ondev; user reviews/merges.
This follow-up changes evidence/docs only; execution source matches7bdfc1b0.
User has authorized all project source/tests/docs/runtime uploads to this repo.

# GitHub authorization — 27 October 2026

The user explicitly authorized all project source, tests, development documents
and runtime uploads to pyTony/PIL-Processor-Instruction-Language: "yes anything for there, go ahead".
Proceed with the CMC dev upload and CI; prepare a runtime delivery after checks.
Main remains a strict runtime projection and delivery PRs remain for user review.

# CMC increment — 27 October 2026

0.17.0-alpha.2 adds CMC(F5) using read_flag/not/flag in a shared PIL
file; no backend-specific semantics. Incoming concrete CF is complemented;
the defined write clears its diagnostic marker, consistent with ADC/SBB.
All other flags/markers, registers and RAM are preserved. Prefix/readonly,
fetch-fault and generated-state tests added; native harness gains CMC with
both carry values and two metadata states (expected 332,728 cases,62 variants,
36 known answers). 184 Rust tests expected; CI execution pending.
Python rotate/carry checker now includes49,152 CMC cases plus the previous
278,576 cases; Rust and native verification are separate.

Previous XCHG source e09b0c9bd7c47f16ba5c7a5e0c68a84b8acd0ea6 passed
Windows/Linux CI40427921270:182 tests,329,896 native cases/61 variants,
34 harness checks,48 backend cases/4,928,770 trace bytes,full256x256
Mandelbrot and standalone77-file runtime/packages on both hosts.
User explicitly authorized GitHub uploads after the earlier automated
approval rejection. Publish dev,verify CI,then prepare a strict runtime PR
from main; do not merge dev into main or merge the delivery PR for the user.

# Two bound register effects and XCHG supplied —27 October2026

First P0 slice permits one staged write per dst/src binding,including
conditional source writes;reads always see incoming state. Active writes that
overlap must assign identical shared bits,or fail InvalidBinding before RAM
commit. Existing single-store and precise fault retirement are retained.
XCHG register86/87 and accumulator91..97 use the shared PIL description.
Memory XCHG/LOCK and arbitrary implicit-register/multi-store effects stay planned.
Seven new tests (182 expected),48 full-state backend cases. Independent Python
exchange checker passed131,216 cases locally. Modern hardware suite expected
329,896 cases/61 variants/34 harness checks;both exchanged native registers
and their upper-half policies are checked. Hosted execution pending.
Runtime export77 files. PR19 was confirmed merged before this increment.
Prepare a separate0.17 delivery PR after checks;main stays a strict runtime tree.

# Resume point after independent work —27 October2026

Stable dev:0.16.0-alpha.1,175 tests and321,784 native cases per Windows/Linux
host. Runtime-only PR19 is ready: https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/19
Source21d65da,delivery e010681. Main remains0.15.0-alpha.3 until user merges.
The175 tests include six new rotate/control tests; do not infer full386 coverage.
No SingleStepTests/test386 vectors or ROMs were run/imported. No project license
has been selected. Do not silently introduce GPL source or an external dependency.

Next substantial work: named multiple-register effects and ordered memory commits
(P0) before stack/CALL/RET; separately start the pinned external386 adapter.
For next bit-operation slice,RCL/RCR need a clear incoming-CF metadata policy;
SHLD/SHRD need independent source/count bindings. CMC is also still planned.
Keep these semantics in PIL,not hand-coded in one execution backend. Retain
literal/native separate encodings,independent defined/preserved/undefined masks,
zero-count retirement/permission checks,alias snapshots and full fault state.

User can stay ondev and run python tests/integration/verify_host_cpu.py onx86-64. Phone
may run cargo test --locked; its hardware test is ignored and must not be counted
as native verification. Main contains no dev test files or handoff. Generated
artifacts stay under target/dist; do not create extra home-version directories.

# 0.16 rotates and carry constants supplied —27 October2026

Adds ROL/ROR8/16/32 register/memory,count1/CL/imm8,and CLC/STC via four PIL
descriptions. No new interpreter/emitter semantic tokens. Preserve other flags,
handle masked-zero/full-width turns distinctly,and retain RMW permission faults.
CI40423654988 passed on Windows/Linux at21d65da9a430d77ee3ad1e658afbeede907ae041:
175 tests,45 full-state backend cases (4,861,954 trace bytes),278,576 independent
Python description cases and321,784 native CPU cases/58 variants/31 harness
checks per host. Full256x256 Mandelbrot and isolated runtime/package checks passed.
Runtime export76 files; PR19 is open and mergeable,awaiting browser review.
Delivery head e010681736c87979f3bee77276e1ae27e4fa8f93; base main9653d8f.
No release/tag or main merge performed. No ARM execution claimed for this increment.
RCL/RCR,CMC and double shifts remain planned. Runtime PR: https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/19
Keep dev separate from main; user reviews/merges the delivery PR. No external386 suite execution claimed.

# Independent overnight work: shifts and multiplication —27 October2026

User authorized substantial independent work while away. First slice extends
host oracle to SHL/SHR/SAR8/16/32 (CL forms) and truncated two-operand IMUL16/32.
All256 count bytes cross boundary inputs; deterministic random pairs and both
carry/metadata states remain. Count-zero preserves flags/markers; active shift
undefined masks depend independently on masked count and width. IMUL compares
only CF/OF to hardware and checks its other four zero/undefined PIL outputs.
CI40422881682 passed on Windows/Linux:226,008 hardware cases/50 variants,
23 harness checks and169 tests per host. Source811af3596bdd5157cff8c3f3c9769de2b8f91b0a.
No runtime change in this verified first slice.
Next candidate: rotate descriptions/decoder/forms with independent oracles.
Keep new runtime work ondev; prepare a strict delivery PR only after checks.

# Logical hardware oracle expansion —27 October2026

Adds AND/OR/XOR/TEST8/16/32 to the development-only CPU oracle. Independent
flag policies partition every bit into defined,preserved,undefined. LogicalAF
is excluded from native value equality; concrete zero and AF diagnostic marker
are checked separately as PIL policy. TEST preserves the full nativeRAX.
CI40419168682 passed on Windows/Linux:168 tests and85,176 hardware cases
per host,39 encoding variants and16 known-answer harness checks. Source
342375e3a732dfe59f4b799358bf743d51cdd496. LinuxAMD CPUID1 EAX00b00f21;
WindowsAMD EAX00a00f11. Existing39 backend trace cases,full256x256 Mandelbrot
and isolated runtime/package checks passed. Record schema2 is28 little-endian
u32 words (112 bytes),with independent masks. No ARM execution claimed.
Runtime unchanged; no new guest instruction support claim.

User reported preceding sourced23ab45 passing52,728 hardware cases on native
Windows/x86_64 AuthenticAMD CPUID1 EAX00a20f10 (ECXfed8320b),rustc1.99.1.
Fingerprint0bc8895949b33008; one selected test passed,166 filtered out.
Artifacts under target/host-cpu-oracle. This is correctness,not a benchmark.

# Unary hardware oracle expansion —27 October2026

Extends the development-only host oracle with INC/DEC/NEG/NOT8/16/32.
CMP AL,CL varies incoming arithmetic flags before BT selects CF0/1. INC/DEC
must preserve CF value and metadata; NOT must preserve all flags/metadata.
Unary cases start both with known and undefined CF metadata. Independent
written masks,12 native known answers and decoded operand bindings are used.
CI40417668829 passed on Windows/Linux AMD hosts:52,728 native cases/27
variants against both backends;167 tests per host. Sourcef6ff393221cb9c771b12556fe76c05336f3559d4.
The initial DEC8 known-answer fixture used the wrong parity bit for7F;
corrected from814 to810 before acceptance. This was a harness fixture error.
Runtime semantics/version/export are unchanged; tooling stays ondev.

User WSL evidence for preceding source48556af:20,280 hardware cases passed
both backends on AuthenticAMD CPUID1 EAX00a20f10,linux/x86_64,rustc1.99.1.
Fingerprint8b8c01e8fdeff584; one selected test passed,166 filtered out.
Artifacts were isolated under target/wsl. This is user-reported correctness,
not a throughput measurement or a full-suite run.

# Initial actual-host CPU oracle —development only

Adds optional x86-64 hardware comparison for ADD/SUB/ADC/SBB/CMP8/16/32,
CF0/1,boundary/random cases and fixed independent mask8d5. Literal native
bytes,CF/flags snapshots and source/sentinel/upper-half checks precede both
PIL comparisons; guest and long-mode encodings are separately recorded.
Six known-answer stub checks; original cases only,not external386 vectors.
Artifacts:target/host-cpu-oracle/run-*/ includingdata,source,CPU/toolchain/source
provenance and first-field failures. Helper python tests/integration/verify_host_cpu.py.
CI40415384652 passed on Linux/Intel and Windows/AMD:167 tests per host,
20,280 native CPU cases per host checked against both PIL backends. Source
24d28740c8d63a0ce393cec05b56320b7833b5c4. ARM hardware test remains ignored;
no ARM run is claimed for this increment.
Source includes only a cfg(test) module; runtime export remains72 files.
Node24 action updates:checkoutv5,upload-artifactv6. User-linked old run40377893902
failed9632f84 due E0271 inMandelbrot argument closure; fixed historically. Its
Node20 warning was separate; Windows was canceled by matrix fail-fast.
No runtime/Cargo version change. Keep tests and tooling ondev,not main.

# 386 completion and modern CPU/x86-64 TODO plan —27 October2026

ISA_COMPLETION_PLAN.md orders P0..P9 for documented386 integer/system work,
with separate undocumented/80387 tiers. ISA_BACKLOG.json tracks55 family/form
planning items,not an opcode completion percentage. Baseline remains0.15alpha.3,
165 tests/39 original backend cases. External/native oracle passes remain zero.
X86_64_VERIFICATION_PLAN.md defines N0..N6: start a modern-PC oracle for existing
8/16/32 ADD/SUB/ADC/SBB/CMP now,then explicit64-bit state/REX/write policies,
wide values through128,memory and managed-stack/control tests. Keep shared PIL
semantics but separate mode-specific rules and independent flag masks.
In parallel build the pinned SingleStepTests one-step adapter. Named multiple
register effects and ordered memory/commit points precede stack/CALL/RET.
OS_COMPATIBILITY_TARGETS.md records the user's Windows milestones with edition
qualifiers: WfW3.11 is the3MB row (2MB without networking),Windows95 has a386DX/
4MB minimum,NT3.51 Workstation target12MB versus Server16MB. These are future
machine goals,not current boot support or guaranteed TTGO memory feasibility.
Plans linked from README/roadmap/external-suite notes; references and history
updated. Documentation-only; no runtime changes or new CPU verification claimed.
Keep this work ondev; no runtime delivery PR or Cargo version bump is needed.

# User Windows alpha.3 verified —recorded27 October2026

Runtime PR #18 is confirmed merged.
User supplied Windows/x86_64 release comparison10000/5:all39 cases matched
4,494,466 trace bytes. Generated median0.5976 ms (50,205,823 guest ins/s),
interpreter4.723 ms (6,352,530 ins/s),7.90x; generated compilation4.271 s
excluded. Cache29997 hits/7 misses/0 invalidations. Direct CPU baseline passed,
0.0022 ms/0.220 ns per iteration,narrower scope; not386 cycles.
Interactive extensions listing bytes/operands confirmed;15 completed instructions,
haltEIP12d,checkPASS. EAX/ECX=FFFFFF80,EDX=FFFFFFFF,EBX=80,ESP/EBP/EDI=FF80,
ESI=85. Debug build2.06 s/release2.27 s separately reported. No execution changes.
External hardware suites remain researched/planned,not yet imported or executed.

# Runtime PR #18 ready —0.15alpha.3

https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/18; runtime head
a1babcdbee46d9c99a9e4ae7e62c2866478f211c,source dev
6b152b91e9d74e3bf3fc5c537351b4b6776ac9ec,base main
ecfdb9a673af6d833d4000814a3299f5ed0986bb.165 tests/39 trace cases passed
Windows/LinuxCI40408105698. Same-width conversions and15-step checked
extensions demo;72-file runtime-only export. After user merges/pulls:
demo extensions;list64;run1000;check;regs;mem16 0x180 1 hex.
External suites researched/licences pinned; plan ondev,none executed/imported.
User review pending; no tag/release. Next work: small pinned SingleStepTests
CPU adapter,then staged stack/control flow toward ROM-level testing.

# Same-width support/demo verified; external-suite plan recorded

Core036ff225fcd30a16079fa48e1387fd29891d8a34 passed CI40408105698:
165 tests,Ubuntu15.27 s/Windows22.70 s;39 full-state cases matched4,494,466
trace bytes. Includes15-step extensions demo,read-only equal-width word reads
and preciseGP/SS/RAM faults. Python263,190 independent cases passed.72-file
isolated build/helpers and unpacked native archive exercise/check the new demo;
full256x256 Mandelbrot regression passed both hosts. No useralpha.3 run yet.
Follow-up changes: help strings list9 demos/5 checkers; docs/provenance/evidence
only, no execution logic change. Help text manually checked; core tests as above.
User suggested SingleStepTests andbarotto/test386.asm. README/licences reviewed
at pinned revisions; dev plan docs/development/EXTERNAL_TEST_SUITES.md records
MIT software/public-domain data forSST andGPLv3-or-later forbarotto. No external
vectors/code/ROM imported or executed. First external CPU adapter must preserve
original state/addresses and compare each backend to hardware; testROM islater.
Prepare separate0.15alpha.3 runtime PR from main; keep test/plan/history ondev.

# Same-width extension compatibility —0.15.0-alpha.3 development

MOVSX/MOVZX16-to16 now accepted via existing equal-width sext/zext PIL tokens.
No special decoder arithmetic; word-source descriptions allow16/32 destinations.
Registers/aliases preserve upper halves and flags; memory forms still word-read
with normal checks. Original demo extensions runs15 instructions then check
verifies all8 regs,flags/markers,RAM180 andhalt. Nine demos now; unsupported
check diagnostic names extensions too. Existing boundary/source tests expanded;
one new demo regression (165 total pending hosted CI).39 compiled cases incl
read-only word sources,GP/SS/RAM faults. Python263,190 independent cases passed.
72 runtime files; isolated/native package smoke transcripts include the demo.
References/provenance updated; no hardware vectors imported/executed. Main/dev
separation retained. Next: hosted CI, runtime export and separate alpha.3 PR.

# Claude release/ISA smoke results recorded —0.15alpha.2

PR17 is merged (API confirmed). User supplied Claude release report:manifest
complete/matching,DELIVERY/Cargo versions agree,warning-free build,selftest/
factorials/smallMandelbrot/loop PASS,hello correct. Custom binary confirmed
MOVZX EBX,AL=80;MOVSX ECX,AL=FFFFFF80;CWDE EAX=FFFFFF80;CDQ EDX=FFFFFFFF;
LEA SI,[BX+DI+5]=85. Host unspecified; this is reported evidence,not a local run.
Same-width MOVSX rejected with no changes,as current profile intends. Encoding
correction:0F BF F8 is DI,AX in16-bit operand size;DI,DI is0F BF FF.
Feature matrix template ondev now explicitly notes16-to16 MOVSX/MOVZX rejection;
this documentation will ship with the next runtime export. No execution changes.
Intel386 tables list widening forms only; SingleStepTests386 metadata consulted:
0FB7/0FBF rows advertise r16/32,r/m16; unprefixed real-mode MOO files exist.
No hardware vectors downloaded/imported/executed; do not claim those passed or
conclude from modern-host execution alone. Consider same-width support with
independent expected-state checks in a future compatibility increment.

# Runtime PR #17 ready — diagnostic follow-up

https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/17 delivers0.15.0-alpha.2.
Runtime head9c40f41cec5971c740573734ad72d456691bbc91,source dev
0ced9f0e9263162f7ffe4259be9f2020d4f8c93a,base main
33377e984e4e7d54b99cf6db2f1e9c57b238b35c (merged ISA PR16).
164 tests/34 trace cases and runtime/native/full-image checks passed both hosts
in CI40405704118. Runtime72 files; tests remain ondev. User reviews/merges.
No new phone0.15 result; no tag/release. Next ISA work: staged stack/call/return.

# 0.15.0-alpha.2 diagnostic follow-up verified

Core patch54149d44cba6079d4ccf4f1b1716ac2f4511821a passed CI40405704118:
164 tests on Ubuntu15.29 s/Windows22.30 s;34-case per-instruction proof matched
4,394,242 bytes.72-file isolated source/helpers and unpacked native deliveries
passed; full Mandelbrot regression matched65,536 pixels/256 checkpoints.
Version metadata bumped to0.15alpha.2 after the core patch because ISA PR16 was
merged separately at main33377e984e4e7d54b99cf6db2f1e9c57b238b35c. Execution
logic unchanged by version/docs/evidence follow-up. Prepare separate runtime PR.
Unsupported check diagnostic fixed,8-demo regression added;5 formatting spots
clarified,not a full clippy/rustfmt rewrite. Runtime README explicitly says
cargo test0 is intentional; automated tests/CI live ondev. Claude's runtime
review passed8 demos; no-tests conclusion does not describe development branch.
No new external sources/code/dependencies. No release/tag; no phonealpha.2 result yet.

# Diagnostic follow-up will be0.15.0-alpha.2

PR #16 merged original ISA head0d4da793e2159ff21ccd129d034d0738a1adfe1d.
Runtime check-message/README/formatting follow-up needs a separate alpha.2 PR.
Core patch54149d44cba6079d4ccf4f1b1716ac2f4511821a is being verified by
CI40405704118 (all164 tests already passed on both hosts; release checks pending).
Version/docs metadata bumped after core patch; execution logic unchanged.

# Claude runtime review follow-up

Claude inspected runtime main0.14alpha.1 and correctly observed cargo test0,
all8 demos/checks passed,cleanbuild/manifest. No-tests conclusion reflects the
intentional export: full tests/CI ondev (163 passed Windows/LinuxCI40404626380).
Do not duplicate tests onto main. Runtime README now explains this distinction.
Valid finding fixed:unsupported check reports no built-in check and names the
4 supported images; incomplete supported programs retain specific failures.
One new regression test covers all8 demos/read-only state (164 pending CI).
Four EIP assignment spacings and separate REPL if lines address reported
ambiguous formatting; no wholesale rustfmt/style rewrite or clippy-clean claim.
Pending runtimePR16 (head0d4da793e2159ff21ccd129d034d0738a1adfe1d) is ready for
ISA expansion; append this tested follow-up only if still open,otherwise export
a separately versioned delivery. Keep development/tests/provenance ondev.

# 0.15 instruction expansion verified on Windows/Linux

Core source6ba1ac3b8affe72702290a067a9c1c95f9626626 passed CI40404626380:
163 Rust tests,Ubuntu14.66 s/Windows31.44 s;34 per-instruction cases matched
4,394,242 trace bytes. Python132,118 independent extension/address cases passed.
Isolated72-file source/scripts/emitted Rust and unpacked native deliveries passed.
Full256x256 Mandelbrot regression matched65,536 pixels and256 checkpoints
(1,134,592 bytes) on both engines/hosts. No phone0.15 result yet. Execution code
unchanged by this evidence/docs follow-up. New instructions: MOVZX/MOVSX,
CBW/CWDE,CWD/CDQ,LEA; all flags/markers preserved. Source bindings independently
typed8/16/32. LEA resolves offset without data segment checks or data RAM access.
Prepare runtime-only delivery/v0.15.0-alpha.1 from current main; user merges.
Next useful ISA work: stack/call/return with explicitly staged register effects.
No release/tag published; preserve main/dev separation and reference records.

# Instruction expansion —0.15.0-alpha.1 development

MOVZX/MOVSX byte-to16/32 and word-to32 (register/memory/high-byte),CBW/CWDE,
CWD/CDQ andLEA16/32 added with original PIL descriptions. Independently typed
source bindings (fixed8/16/32 per program); destination/read-dst still operand
width. Interpreter/emitter validate ranges before effects. LEA reuses effective
address resolution/read_address,never translates/accesses data RAM/segments;
CS fetch remains checked. Mixed operand/address sizes and overlap are tested.
All new instructions preserve flags/undefined metadata. Six new Rust tests
(163 total pending hosted CI),extended generated-function test and8 new full-state
cases (34 total). Independent Python132,118 extension/address cases passed.
Six new PIL files; runtime72 files. References/credits record consulted Intel386
manual entries. No external code/data/dependencies imported. Main stays runtime-only.
Next: Windows/Linux CI,then export and PR from main336610f56b46fd69a6aa5a2e2354dc64311800a5.

# User phone full-image comparison confirmed —0.14.0-alpha.2

User Termux android/aarch64 release --compare-mandelbrot256/32 passed the
26-case gate (4,273,138 exact per-instruction trace bytes),all65,536 reference
pixels and256 CPU/RAM/flags/queues/stop checkpoints (1,134,592 exact bytes).
Both engines completed12,940,344 guest instructions and255 TX retries.
Generated Rust151.897 ms vs cached interpreter2991.931 ms,19.70x in one cold
render each. Verifier compilation17.165 s and image compilation2.706 s excluded.
Checkpoint capture/draining included; setup/reference/files/startup excluded.
Not a median benchmark or386 cycle measurement. Runtime PR #15 is confirmed
merged. No execution changes.

# User phone alpha.1 comparison confirmed

Termux android/aarch64 release0.14.0-alpha.1,10000 loop iterations,5 measured
samples plus1 excluded warmup:all26 cases/4,273,138 trace bytes matched,
including mandelbrot2 (291 steps),near branch and jump faults. Generated median
0.700462 ms (42,833,159 guest ins/s),cached interpreter7.168 ms (4,185,439 ins/s),
10.23x; generated compilation16.910 s excluded. Cache29997 hits/7 misses/0
invalidations. PC_NATIVE unavailable on ARM64 as expected; emitted Rust does
execute natively on the phone. This is the counted-loop comparison,not a full
256x256 render or alpha.2 --compare-mandelbrot result. No execution changes.

# Runtime PR #15 ready for user review

https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/15 delivers0.14.0-alpha.2.
Runtime head46053bcd2193060477efa43c0cbc6a8647b5e5c1; source dev
441844483574e5b55c7eb8691fdce7ff828a6a4c; base main
cf8cd1cbdc1843f4a92db9de44a820ace3dacf1c.66-file runtime-only projection.
Windows/Linux157 tests and full-image comparison passed CI40384865363.
After user merges:git pull --ff-only origin main; Windows
.\tools\mandelbrot.ps1 -Compare; shell sh tools/mandelbrot.sh --compare 256 32.
No user alpha.2 full-image comparison reported yet. Keep follow-up development
on dev; main only runtime exports. No release/tag published.

# Full-image backend comparison verified —0.14.0-alpha.2

Core dev a5db4e29542b4b62bdcc4389df17e741de8d094e passed CI40384865363:
157 tests on Ubuntu11.13 s/Windows26.02 s; existing26-case per-instruction
proof still matched4,273,138 bytes. Full256x256/32:65,536 pixels,12,940,344
instructions,255 retries each engine. All256 drain/halt CPU/RAM/flags/serial/
stop checkpoints matched1,134,592 bytes. Generated/interpreter single render:
Ubuntu110.936/1283.570 ms (11.57x),Windows232.995/2930.892 ms (12.58x).
Image compilation0.616/1.792 s excluded,as is the separate verifier build.
Includes checkpoint capture/draining; excludes setup/reference/files/startup.
Standalone66-file source/scripts and unpacked native delivery checks passed.
Follow-up files correct old docs and record evidence; execution source unchanged.
User Windows0.14alpha.1 normal render1484.024 ms is separately recorded.
Prepare delivery/v0.14.0-alpha.2 from main cf8cd1cbdc1843f4a92db9de44a820ace3dacf1c;
user reviews/merges in browser. No tag/release; development stays dev.
Next: user full-image comparison,then additional device/machine-state support.

# Full-image compiled comparison —0.14.0-alpha.2 development

PR #14 is merged at main cf8cd1cbdc1843f4a92db9de44a820ace3dacf1c.
User Windows0.14alpha.1 full256x256/32 passed65,536 reference pixels,
12,940,344 steps in1484.024 ms,255 retries;43 cache entries,12,940,557 hits,
43 misses,no invalidations/evictions. This is one interpreted render.
New optional --compare-mandelbrot gates with26 per-instruction cases, then
compares full-image pixels plus CPU/RAM/flags/queues/stop at serial-drain/halt
checkpoints and exact step/retry counts. Single cold render each; capture/draining
included,setup/reference/files/compilation excluded. Existing interpreter image
render and REPL unchanged. Two tests added (157 total pending hosted CI).
Original code, no new external sources or dependencies. Main stays runtime-only.
Next: validate both hosts, export66 files and prepare separate runtime PR.

# Mandelbrot verified — runtime PR #14

https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/14 awaits user review. Core source
6c7297ea7c4075e73bb5738167ead7a496152f11 passed CI40378440616:155 tests,
Ubuntu13.60 s/Windows17.87 s;26 compiled cases/4,273,138 matching trace bytes.
Full256x256/32 rendered65,536 exact pixels in12,940,344 instructions,255 TX
backpressure retries:Ubuntu1599.244 ms/Windows1664.788 ms (single renders).
Independent Python PGM/BMP checks passed,rasterSHA256
3855106a06087a62fdfc6e322767988e441137f5e13071b473f43e2f20140619.
Standalone66-file source,helpers,emitted Rust and unpacked render passed.
Full image is interpreted; compiled proof includes only tiny2x2 image. Output
BMP/PGM/guest.bin/report stays under target/mandelbrot; no VGA/OS/firmware.
Delivery head daa9e99d095e7202006598401d1905290edd4acc based on main df69e8d622b42167b44ad6eded4f0826736e04bc.
No user0.14 run yet; no release/tag published. WSL0.13 comparison recorded.

# Mandelbrot workload development —0.14.0-alpha.1

Original dynamically assembled Q12 guest renders powers-of-two2..256 with1..64
iterations. Default CLI256/32,debugger demo8/16. Serial mock streams pixels;
host drains TX on backpressure,checks every pixel against math reference before
writing BMP/PGM/guest.bin/report under target/mandelbrot. No larger guestRAM
or VGA. Runtime full image stays token-interpreted; tiny2x2 case joins compiled
proof (26 cases). NearJcc0F80..8F,relative JMP EB/E9 use PIL flow. Seven tests
added (155 total pending CI). Full256/32 release render and independent Python
PGM/BMP oracle added to CI on both hosts. Runtime66 files. CLI render validates
bounds before artifacts and limits instructions. Next: image performance/native
backend and additional device/machine-state support,without implying OS boot.

# Readable listing runtime PR #13 ready

https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/13 contains the alpha.3 listing follow-up.
Delivery head6b193b23c11946855b87d4bf6221ddde74fe5a6c based on main7efaf780d0041b9c6c56260810f87940a4b4d175;
source dev d57ca83e80ec1ce247478a59be9616aa1610546a. Execution code matches
CI-tested0e2d8d495f84c27830dda4ae0cf31579247e9afd (148 tests,23 matching
cases); version/docs metadata updated separately. PR #12 already merged
memory dumps. No user alpha.3 listing result yet; no release/tag published.

# Readable listings verified — alpha.3 follow-up

User merged typed-dump PR #12 before the listing addition; main7efaf780d0041b9c6c56260810f87940a4b4d175
contains dumps,not readable listings. Prepare separate runtime alpha.3 PR based
on that main. Listing code0e2d8d495f84c27830dda4ae0cf31579247e9afd passed
CI40374526560:148 tests,Ubuntu8.32 s/Windows18.29 s;23 cases/3,044,833 bytes.
Standalone62-file source/emitted/native package checks passed. Version/docs
metadata changed toalpha.3 afterward; execution source unchanged. Preserve
main/runtime separation; no user listing run or release/tag claimed.

# Readable instruction listings added to pending dump delivery

User found factorial listing uninformative. Decoder labels now contain actual
registers,immediates,memory sizes/segments/EA expressions and branch targets.
list shows bytes and * atEIP; list [COUNT] and list ADDRESS COUNT accept1..256.
Default16; stop atHLT/end/error. Predecoded examples show only existing labels.
Formatting is derived from decoded operands,not a separate decoder. Four tests
added (148 total pending CI). Numeric fixture generator now names actual
registers instead of r0 etc.; guest bytes unchanged. Append to pending PR #12
if still open,or make a new runtime-only follow-up if user already merged it.

# Typed dumps verified — runtime PR #12

https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/12 awaits user review. Dev code
381cac63ee71c552d248177ba0156e07ddce7b79 passed CI run40373417827:
144 tests,Ubuntu12.39 s/Windows16.80 s. Existing23 cases match3,044,833 bytes;
standalone62-file source, launchers, generated Rust and unpacked native checks
passed. Runtime head52834b3e0dbefbf724408b21dedb4cce19647568 is based on
main4e87b848590f85a842d03b84bd23bb6a3fcbbaa9 after merged PR #11.
New mem8/mem16/mem32 values/ASCII/decimal documented; no dump user run yet.
User Windows0.13 alpha.1 multiplication/shift proof passed all23 cases and
REPL startup. No release/tag published. Next: fixed-point Mandelbrot workload.

# Typed memory dumps —0.13.0-alpha.2

New mem8/mem16/mem32 ADDRESS [COUNT] [hex|dec]. Count is values1..256;
defaults16/8/4 values (16 bytes). Little-endian,unaligned,16-byte rows,
printable ASCII0x20..7e with dots for others. Decimal is unsigned.
Full-range validation before formatting; read-only operation, legacy mem unchanged.
Four tests added (144 total pending CI). Existing23 backend cases unchanged.
User merged PR #11 while dumps were under development. Prepare a separate
runtime-only dump PR based on that new main. Never merge dev into main.
No external sources/dependencies used for this debugger feature.

# User PC factorial workload confirmed

Latest user transcript:336 steps,halt146,PASS all12 results incl479001600;
0.979 ms. Stress100 passed1200 results/33600 instructions in89.580 ms including
setup/verification.18 cache entries/319 hits/18 misses/0 invalidations. Surrounding
session0.11; transcript has no banner. This is not a0.13 user test.

# Shifts and documentation verified — runtime PR #11

https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/11 is ready for review; supersedes
unmerged PR #10 and includes its signed IMUL implementation. Core source
1a35fa53fcddd5a89e86813699736e5cc3c68832 passed CI run40371543845:
140 tests,Ubuntu12.43 s/Windows22.00 s. All23 cases matched3,044,833 bytes.
Standalone62-file source, scripts, emitted Rust and unpacked deliveries passed.
Python59,940 shifts+65,680 IMUL+1,184,058 arithmetic/logical+1,030 conditional
cases passed. Later docs-only changes have separate link/checksum checks.
Docs indexes, direct launch examples, all7 demos and default100-step behavior
are documented following user feedback. User PC remains on main; no new0.13
phone/PC run supplied. Next: actual fixed-point Mandelbrot image workload.
Keep dev/main separation; no tag/release published.

# Shifts and debugger discoverability — 0.13.0-alpha.1 development

SHL/SAL,SHR,SAR8/16/32 supportcount1/CL/imm8 and register/memory. Generic
shl/lshr/ashr total shifts, ult comparison and flag_if conditional flag effects
keep x86 count masking/flags in PIL. Counts mask31; zero preserves flags and
markers; CF undefined for SHL/SHR count>=width, OF undefined ifcount>1,
AF undefined ifnonzero. Memory RMW validates writes even atzero count.
Six tests added (140 total pending CI);23 verifier cases;62 runtime files.
Independent Python shift oracle added. README now starts with direct launch
commands because user couldn't find them after building (guide was in docs).
Current main remains0.11; runtime projection also includes0.12 IMUL. Prepare
one runtime-only PR based on current main, superseding PR #10 if unmerged.
Next: actual fixed-point Mandelbrot image workload (shifts/multiply ready).

# User PC full comparison verified — 0.11.0-alpha.1

Windows/x86_64 user run10000/5 matched14 cases/2,460,193 bytes. Generated
median0.293500 ms,102,224,872 ins/s; interpreter4.080 ms,7,353,496 ins/s;
13.90x; compilation2.294 s excluded. Direct CPU arithmetic passed,0.002200 ms
median/0.220 ns per iteration; narrower scope, not guest386 cycles. Earlier
standalone10000/3 interpreter median3.216 ms/9,330,161 ins/s is a separate run.
Both phone and PC0.11 comparisons now confirmed.0.12 user verification remains
pending. No new tests or implementation changes.

# First Windows user interpreter run recorded

User v0.11.0-alpha.1 Windows/x86_64 release bench defaults passed:1000/3,
median0.438 ms,6,853,035 ins/s;2997 cache hits/7 misses/0 invalidations.
Full PC generated/native comparison still unreported. Phone used10000/5;
keep sample scopes separate. Current0.12 implementation remains host-tested
only. No implementation change in this evidence update.

# Signed multiplication verified — runtime PR #10

https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/10 is ready for review. Core dev
c1a91bcaa82a555e2b7ec3d4682729d6619ff93a passed CI run40367901727:
134 tests, Ubuntu10.65 s / Windows18.35 s. Eighteen full-state cases matched
2,535,361 trace bytes. Standalone59-file source, emitted Rust, launchers and
unpacked native deliveries passed. Python65,680 IMUL cases passed in addition
to1,184,058 arithmetic/logical +1,030 conditional cases. Runtime delivery head
7cada78793347cc676a288cafd7b33608ac5c431 based on main37848d2753fa8a7724caf2208dd27959bf0b8c63.
No phone or user PC run yet for0.12. No tag/release published. Next: shifts
and a fixed-point image workload; keep development on dev and main runtime-only.

# Signed multiplication development — 0.12.0-alpha.1

Generic sext and modular mul tokens added; imul.pil uses double-width products,
truncation and sign restoration to compute CF/OF. PF/AF/ZF/SF undefined.
Decoder adds0F AF,69/6B for16/32 bits, memory sources and signed immediates;
no implicit AX/EDX:EAX form or byte multiply. Six new tests (134 total; host CI passed (see above));18 verifier cases;59 runtime files. Generic boundary tests through64 bits
compare emitted Rust with interpreter and independent expectations. Python
oracle65,680 signed IMUL cases in addition to existing arithmetic/conditions.
Fixture initialization patches RAM before applying read-only protection in both
runners. Windows PC comparison uses target/windows; WSL target/wsl.
Next: shifts for fixed-point Mandelbrot; then an actual image workload.

# User phone expanded ISA verified — 0.11.0-alpha.1

User Termux android/aarch64 run sh tools/compare.sh 10000 5 passed all14
cases and matched2,460,193 bytes. ALU8/16/32 each31 steps; read-only TEST
succeeded and NEG faulted before retirement. Generated median0.690346 ms,
43,460,815 guest instructions/s; cached interpreter7.091 ms,4,231,275 ins/s.
Observed10.27x; generated compilation10.230 s excluded. Five samples plus one
excluded warmup. User PC comparison remains unreported. This is a fixed-image
proof, not native REPL/JIT or 386 cycles.

# Instruction expansion verified — PR #9

Runtime-only PR https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/9 is ready for review.
Core dev aab72b00d47f77aa31ad30abb404070472fcb49c passed CI run40364437807:
128 tests, Ubuntu7.50 s / Windows16.08 s. Fourteen full-state cases matched
2,460,193 bytes; isolated58-file runtime, emitted Rust, launchers and unpacked
deliveries passed. Python1,184,058 arithmetic/logical +1,030 conditional cases
passed. Runtime head b043980156a81306b1957e9d56047ef737b3ed82, based on
main3923d9f0020fc0858097c5e18bf4ab1ff1bb8465. No new phone run reported.
No release/tag published; preserve dev/runtime-main branch policy.

# Expanded instruction profile — 0.11.0-alpha.1 development

OR/XOR/TEST/NOT/NEG/INC/DEC/NOP added in PIL and monitor decoder. Binary
ALU supports register/memory both directions, accumulator immediates and
80/81/83 groups. F6/F7 /0 TEST,/2 NOT,/3 NEG; FE/FF /0 INC,/1 DEC;
40..4F INC/DEC;90 NOP. Unsupported-opcode tests now use62 instead of90.
Operand locations are bound into PIL before validation; no duplicated CPU flags.
Six new tests,128 total; host CI passed (see above); compiled proof14 cases (ALU8/16/32,
readonly TEST/NEG added). Runtime export58 files. No stack/multiply/shifts yet.

# User phone compiled backend verified — alpha.2

User ran sh tools/compare.sh 10000 5 on Termux android/aarch64.
All9 cases matched2,046,769 bytes. Generated median0.764269 ms,
39,257,120 guest instructions/s; cached interpreter median6.890 ms,
4,354,547 ins/s. Observed9.02x; compilation5.201 s excluded.
PC_NATIVE is explicitly unavailable on aarch64, as expected; generated Rust
compiled and executed natively for the phone. User PC comparison remains pending.
This is a guarded fixed-image proof, not a native REPL or 386 cycle estimate.

# Alpha.2 verification complete — runtime PR #8

https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/8 awaits user review. Core dev source
cdb5fc396617071a134fc65ce67807cf56dc68f3 passed CI run40360385843:
122 tests on Ubuntu (8.35 s) and Windows (12.67 s). Nine cases matched
2,046,769 trace bytes; verification-only command, isolated 50-file runtime,
generated Rust and unpacked native deliveries passed. PR delivery head
f09ec201a353b7ee5c9d7bcf18b281ddbbfc74fc. No release/tag published.

# Verifier diagnostics — 0.10.0-alpha.2 development

Alpha.1 runtime PR #7 was merged as dc9e3f3351aca235aea2d20da48f88a966e328cc.
User Termux alpha.1 release loop 10000/5 passed: uncached median368.701 ms,
81375 ins/s; cached7.135 ms,4205340 ins/s,29997 hits/7 misses/0 invalidations.
Observed cache ratio51.67x. Generated-Rust phone and user PC runs remain pending.

Alpha.2 adds first-divergence case/step/instruction EIP/field diagnostics,
bounded trace parsing (including equal malformed inputs), and saves both
trace files before comparison. Two regression tests added,122 total; host CI passed (see verification above).
No new guest instructions. Develop on dev; export runtime-only delivery to main.

# Alpha verification complete — PR #7

Runtime-only alpha candidate: https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/7
Core dev source ca195663533ad41a6f50952442bf6a38d1a92447, CI run40341288842:
120 tests on Ubuntu (8.20 s) / Windows (14.03 s); verifier matched 2,046,769
trace bytes across9 cases. Verification-only mode and isolated/unpacked native
comparison passed. Compiled Rust vs cached interpreter 10000/5 samples:
Ubuntu0.380 vs3.077 ms; Windows0.421 vs4.664 ms. Direct x86-64 CPU arithmetic
baseline0.003391/0.003100 ms is a different scope, not 386 MHz. All timings
exclude generated compilation (1.818 /3.346 s) and process startup.
User phone generated/native and PC results remain unreported. Alpha candidate
PR includes feature matrix/shared Windows-WSL build targets. No release/tag
published. Keep development on dev and runtime-only projection on main.

# v0.10.0-alpha.1 development

User authorized generated-Rust comparison and alpha feature matrix; alpha is a
candidate PR, not a published GitHub release/tag. New native.rs composes
fixed-image Rust runners from emit_rust_functions (shared with --emit-rust),
compiles with rustc -O and compares exact full-state instruction traces via
trace.rs. Nine cases: selftest/hello/factorials/loop17, store/branch faults,
changed-code stop and RX-wait/TX-full. Timed native loop guards code and uses
black_box per step; no JIT or native REPL. Compare helpers build release.
120 dev tests pending CI; runtime export50 files. Native proof needs local
rustc. Normal packaged debugger does not. User phone cached baseline now
6.988 ms / 4293668 ins/s vs uncached351.526 ms /85351 ins/s (~50.3x).
Phone native result unreported; user will also benchmark PC. Shared source
Windows/WSL uses separate CARGO_TARGET_DIR (target/windows vs target/wsl).
Feature matrix belongs in runtime docs; all tests/history remain on dev.

## Previous notes

# v0.9 cached interpreter verified on hosts

Runtime-only PR #6: https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/6
Source dev bf9e681065cf26f976954ea9a5a997604d4d7582, CI run 40336149129:
116 tests passed on Ubuntu (5.24 s) and Windows (10.81 s), isolated 45-file
runtime, generated Rust and unpacked native deliveries in both cache modes.
Release loop 10000 iterations/5 samples: Ubuntu 2.812 ms cached vs 157.096 ms
uncached; Windows 4.019 ms vs 216.011 ms. About 54-56x on CI hosts; do not
extrapolate phone speed. Last cached sample 29997 hits, 7 misses, no invalidations.
Phone cache result is unreported; old v0.8 phone median was 340.420 ms / 88135
ins/s. Engine remains token interpreter. Future decoder mode/translation state
must participate in the image/cache identity and hit fetch checks. No MMIO,
paging or native/JIT execution model is introduced by this cache.

# v0.9 cached interpreter development

Engine remains PIL token interpreter. Generated Rust is separate. New cache.rs
stores up to 256 shared decoded/PIL descriptions, matches full Image/segment
context and re-fetches/checks every encoded byte on reuse. No RAM writer hooks
are needed; poke/guest writes invalidate on next use. Errors never cached.
Registers/flags/addresses/permissions are live at each instruction. Cache mode
persists on reset/load; entries/stats clear. Whole-cache flush at capacity.
REPL cache stats/on/off/clear; bench follows mode; shell --bench --uncached and
PowerShell -Uncached compare. Every sample starts cold; warmup is separate.
116 tests supplied; host CI pending. Main is a 45-file runtime-only export.
User v0.8 phone baseline: release 10000 iterations / 5 samples, median
340.420 ms, 88135 ins/s on android/aarch64. Full debug loop and stress passed.
See revision history JSON for all timings. No phone cache result yet. Preserve
all dev tooling/history here; never merge dev into main.

## Earlier notes

# v0.8 host verification complete

Runtime-only PR #5: https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/5
Dev source 2ff2bcb89bbc03ac46870413a6dabfb7cd5d90b9 passed 101 tests on
Ubuntu (7.71 s) and Windows (13.29 s), numeric CLI, release benchmark helpers,
standalone 44-file runtime and unpacked native delivery numerical checks.
CI: https://github.com/pyTony/PIL-Processor-Instruction-Language/actions/runs/40331078455
Phone numerical results remain unreported. Time includes current decode/PIL
compile overhead; do not claim 386 cycles or hardware MHz. Mandelbrot remains
future work. Development stays on dev, main uses the separate runtime export.

# v0.8 numerical workload development

User confirmed v0.7.1 Hello-world on Termux: 28 steps, halt 0x138, correct
14-byte console/TX text including newline. New work: factorials 1!..12! guest
(71 bytes, 336 instructions, halt 0x146) and counted loop (27 bytes, default
65536 iterations / 196611 instructions, halt 0x11a). No new ISA or decoder ops.
Timing includes decoder and PIL compilation; benchmark excludes image setup,
result checking and console I/O. One excluded warmup; fresh state per sample.
Time respects debugger stops and 1M-step bound; stress verifies every table.
101 dev tests supplied; hosted CI pending. Mandelbrot postponed until signed
multiply/shift and image output exist. Runtime-only export is 44 files. Keep
all tests, logs, tools and this handoff on dev; never merge dev into main.

## Earlier notes

# v0.7.1 Hello-world verified on hosts

PR #4: https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/4 (runtime-only main delivery).
Dev source c1eca198 passed 94 tests on Ubuntu (5.90 s) and Windows (10.60 s)
in CI run 40324429616. Isolated runtime and unpacked archive Hello-world serial
transcripts passed. User has not yet reported phone Hello-world execution.
Keep full tests/history here on dev; never merge this branch into main.

# Current v0.7.1 work — Hello-world

User confirmed the v0.7 diagnostic selftest on Termux: 63 steps, PASS, EIP=1cb,
DX=600D, RAM signatures and console/TX byte 41. Add demo hello (57 guest bytes,
28 steps, output Hello, world! plus newline), --write-hello and build/package
integration. 94 dev tests supplied; host CI pending. Keep tests/history here
on dev and export a 38-file run/build/user-doc tree for a separate main PR.

## Earlier notes

# Current PR status

PR #2 is closed. PR #3 (delivery/v0.7.0 -> main) is the runtime-only delivery,
not a merge of dev. Its 36-file tree is exported from dev 0cb33f73 and verified
on Ubuntu/Windows in CI run 40320291757. The full 92 dev tests, isolated user
build/debug/serial/generated-Rust checks and unpacked ZIP checks passed.
Keep all future development on dev; refresh main only through runtime exports.

# Branch policy correction — runtime-only main

Keep development on dev. Never merge dev directly into main. Main contains
only portable run/build source, embedded ISA descriptions, compile/debug
scripts, sample program and user-facing documentation. Tests, oracles, CI,
export/package tools, history/design notes and this handoff remain on dev.

Export with python3 tools/export_runtime.py EMPTY_DEST --source-ref DEV_SHA.
CI adds --verify to compile/run the isolated export, exercise platform scripts
and compile generated Rust. Propose the exported tree on a delivery branch
based on main. Runtime source drops cfg(test) path modules requiring dev files.
Native archives also carry user docs/credits only. PR #2 (dev -> main) is
superseded by a runtime-only delivery PR. Preserve all development history here.

## Previous status (branch promotion policy above supersedes older notes)

# Current continuation status — v0.7 development

Develop on dev; main is the reviewed user delivery branch. The user approves
PRs in the browser and pulls in ~/pil_proof. Keep build output in target/ or
dist/, not extra directories in home. Use PRs instead of patch-only delivery.

Baseline: main 13ea986c53384cdfd9103cc346c9d32ebeed8881 (merged PR #1).
v0.6 passed 65 Rust tests on Termux in 9.47 s.

v0.7 adds address.rs (decoded 16/32-bit offsets and normalized loaded caches),
execute_segmented and generated execute_with_segments; checks occur per token
width/direction before RAM access. A later branch fault cancels a translated
staged store. StackSegment(0) distinguishes SS bounds. Descriptor loads and
privilege checks are caller responsibilities; paging/A20/interrupts are absent.

guest.rs decodes a small documented raw-binary monitor profile in 4-KiB RAM.
The original 204-byte programs/selftest.hex + listing are reproduced by
python3 tools/build_selftest.py --check. Rust writes the actual .bin during
build. Do not claim a general 386 decoder, UART, full HLT semantics or OS boot.

sh tools/build.sh; sh tools/debug.sh; serial rx 41; run 1000; check.
Automatic: sh tools/debug.sh --check. Windows: tools/build.ps1 / debug.ps1.
Successful TX appears automatically in console as hex/escaped text without
draining the queue. Check uses output history, so serial tx does not spoil it.
Selftest requires DX=600D, four RAM signatures and TX=41. DX=DEAD means failure.

92 Rust tests supplied, including 153 segmented generated/interpreted cases.
Core commit 56f194fd passed 92 tests on hosted Ubuntu (5.88 s) and Windows
(11.42 s); selftest passed 63 steps on both. Build/debug scripts and native ZIP
creation passed. Final packaging validation also checks the unpacked launcher
and serial transcript. No local Rust toolchain. Do not equate host CI with a
new Termux run. Native ZIPs are host-specific, not Android/ESP32.
See docs/development/STATUS.md and docs/DEBUGGER.md for current limitations.
No third-party code imported; keep provenance and revision logs/checksums.

## Historical handoff snapshots

# Current continuation status — v0.6 working patch

Repository: https://github.com/pyTony/PIL-Processor-Instruction-Language (private), main; inspected base
commit cfd4143512497c8afd28df9ef6739a96fc62b9f0. The user completed the first
push. Work remains in ~/pil_proof and updates remain patches.

v0.5 is verified on the phone: 46 tests passed in 4.27 s; REPL starts. The
user observed echo waiting, RX injection and two steps, but did not show the
final serial tx response. Older verification records are preserved below.

The v0.6 patch adds src/memory.rs, load_ram/store_ram/add_ram descriptions,
read_address/load/store tokens, execute_memory and generated
execute_with_memory, RAM fault metadata, and mem/poke/protect debugger commands.
Memory is flat, little endian, unaligned, with 8/16/32-bit data and 32-bit
addresses. At most one staged store and no loads after it are permitted.
All RAM/store checks precede mutation; a later branch fault cancels the staged
store and CPU effects. This is NOT a model for rollback of MMIO/device effects.
MemoryAccess is an emulator bounds/protection error, NOT x86 #PF; there are
no page tables, CR2 updates, segment translation or instruction fetch yet.

User-confirmed Termux result on 26 October 2026: 65 Rust tests passed,
0 failed, 0 ignored, 0 measured, 0 filtered out, in 9.47 s.
The authoring environment has no Rust compiler; Rust verification is from
the user's phone.
Run cargo test --locked, python3 tests/integration/verify_memory.py, and the existing
Python oracles. Generated Rust embeds flow.rs and the non-test portion of
memory.rs. A generated-memory test compares 560 cases, including cancelled
stores and protection/bounds errors. Legacy arithmetic/flow tests remain.

Smoke test: cargo run -- --repl; demo memory; step; mem 0x10 4; step; regs.
Expected memory: 78 56 34 12; EAX after second step: 12345678.
After reset; protect 0x10 4; run, expect a RAM write fault at EIP=0x300
without changing CPU/RAM. New RAM is 256 bytes per debugger demo; reset restores
initial RAM and removes debugger protection. This is not a binary loader.

Priorities: add explicit effective-address/segment context
and controlled fetch/decode. Maintain source/attribution/revision logs. Do not
copy repository-backed source into an additional artifact store; use the Git
project and patches. No third-party emulator code has been imported. No own
project licence has yet been selected. Do not invent one or publish a remote
change without a task requiring it.

## Previous continuation notes (historical)

# PIL PC emulator — continuation guide

Updated 26 October 2026. Read this before changing the project.

## Goal and user requirements

Build a PC emulator, initially a 386 suitable eventually for Windows 3.1x.
The CPU is described in a width-aware language with pure operations and
explicit flag/state effects. Execute validated tokens in Rust first; generate
Rust source from the same tokens second. ARM/native backends can come later.

The eventual board is the user's TTGO with original ESP32, VGA, PS/2
keyboard/mouse, SD card and WLAN. Preserve the existing emulator's
Internet/WLAN-to-SD system/disk-image installation workflow. Exact upstream
installer/board revision is not yet identified. Tiny386 devices are candidates
for reuse behind an adapter; no third-party emulator code has been imported.
Windows edition called “3.12” by the user remains unconfirmed; use 3.1x as the
provisional scope, standard mode before enhanced mode.

Work in **~/pil_proof**. Do not create new version directories in the home
folder. Deliver guarded in-place patches. Preserve Cargo.lock, target/ and
unrelated user files. Maintain references, licences/attribution/thanks,
revision history and source checksums. Prepare the first GitHub push, but
do not invent a remote repository or a project licence.

## Confirmed baseline

The user installed Rust/Cargo 1.99.1 in Termux and reported:

| Version | Rust results | Reported test execution time |
|---|---|---|
| 0.1 | 7 passed, 0 failed | 0.67 s |
| 0.2 | 14 passed, 0 failed | 2.57 s |
| 0.3 | 20 passed, 0 failed | 3.30 s; then 3.39 s in ~/pil_proof |
| 0.4 | 28 passed, 0 failed | 4.30 s |
| 0.5 | 46 passed, 0 failed | 4.27 s |

v0.4 includes ADD/SUB/CMP/ADC/SBB/AND, 8/16/32-bit values and wider
intermediates, register views, complete arithmetic-flag classification,
undefined-output diagnostics, SETcc, select/write_if, EIP, Jcc, supplied
decoded displacements, protected-code limit checking and restartable fault
results. Interpreter and generated Rust are compared by tests.

## Current patch: v0.4 to v0.5

Adds bounded mock serial RX/TX and a host terminal REPL. Cleans the root for
GitHub and moves unit tests to tests/unit/. **The user verified all 46 Rust tests in Termux: 46 passed, 0 failed, 4.27 s.**
The user also compiled and launched cargo run -- --repl (2.67 s compilation),
with the pil> prompt displayed. Interactive command behavior has not yet been
reported by the user. The authoring environment still has no Rust compiler;
these are user-reported results, separate from local Python/migration checks.

Apply the supplied pil_v04_to_v05.py from inside the existing project.
It checks v0.4 implementation hashes, preserves/merges old documentation,
migrates owned files, and leaves generated/unrelated files alone.

Expected layout:

- src/main.rs: language validator, interpreter, Rust emitter, CLI entry.
- src/flow.rs: shared flow context/error types; also embedded in generated Rust.
- src/serial.rs: nonblocking SerialTransport and bounded MockSerial.
- src/debugger.rs: predecoded demos, breakpoints, commands, stdio REPL.
- isa/i386/: instruction and condition descriptions.
- tests/unit/{cpu,serial,debugger}.rs: unit-test modules.
- tests/integration/verify_descriptions.py and tests/integration/verify_flow.py: independent oracles.
- docs/: language, debugger, roadmap, reference/credits, history and Git notes.
- Cargo.toml, Cargo.lock, README.md, CLAUDE.md and Git rules at root.

## Immediate verification

```sh
cd ~/pil_proof
cargo test
python3 tests/integration/verify_descriptions.py
python3 tests/integration/verify_flow.py
cargo run -- --repl
```

The CPU tests remain unit tests with access to private parent items. They
are included using #[cfg(test)] #[path = "../tests/unit/..."] mod tests;
do not accidentally make them standalone integration crates.
Rust include_str! paths now point to ../isa/i386/. Python scripts locate that
directory relative to the project root. Preserve generated flow.rs embedding.

REPL smoke test:

```text
list
break 0x102
run
flags
step
continue 100
demo echo
run
serial rx 41
run
serial tx
quit
```

Counter uses EAX=3, EBX=1 and ends at harness EIP 0x108. Echo waits on RX,
transmits one byte and stops; serial tx should show 41. Console commands and
guest serial bytes are separate. Empty RX is distinct from byte zero.
Full TX waits without advancing EIP; injection is all-or-none.
Run is bounded to 1..10,000 steps. Continue skips the breakpoint just reported
once, then stops again if execution loops back. Reset retains breakpoints and
clears queues; loading a demo clears breakpoints.

## Important limits

No raw x86 binary loader, instruction fetch/memory, PC devices, guest exception
delivery, real UART, board build, network/SD installation or Windows boot yet.
MOCK_RX/TX and HARNESS_HALT are debugger harness operations, not implemented
x86 I/O/HLT instructions. The serial mock is not an 8250/16550 UART model.

Undefined flags have a concrete deterministic value plus a diagnostic mask;
they are not compiler poison or Rust UB. This is not full uncertainty taint
tracking. Faulting branches do not commit staged CPU writes. A supplied code
limit is not full segmentation.

The current code uses std, heap vectors/queues and host subprocess tests.
For TTGO compilation, separate host parsing/source generation/debugger from
an embedded core; precompile descriptions, bound/reuse buffers, then add board
drivers through Rust/C/C++ adapters. Espressif's Xtensa toolchain is the route
for original ESP32; cross-compiling this host CLI unchanged is not the goal.

## Next work

1. v0.5 now passes all tests on the user's phone; perform the REPL smoke test
   above and record the observed interactive results.
2. Review REPL/serial behavior and establish the embedded transport boundary.
3. Add memory and restartable effects, then binary decode/device integration.
4. Inspect the actual existing TTGO emulator/installer and reusable drivers.
5. Before first push, review staged files, Cargo.lock and attribution. See
   docs/GITHUB.md. No remote is configured by the patch and no project-wide
   distribution licence has been selected.

Keep changes incremental. Distinguish user-reported Rust results from local
Python/package checks. Do not claim Windows or hardware compatibility from
arithmetic/debugger tests.
