# DOS demo programs

Original programs for trying Dine from the FreeCOM prompt. FACTOR and MANDEL
use 8086 instructions and DOS output only (AH02/AH09), and end with AH4C.

| Program | What it does |
|---|---|
| `FACTOR.COM [n]` | Prints 0! to n! (n up to 99, default 25) as exact decimal numbers. |
| `RECURFIB.COM [n]` | Recursively computes F(0) through F(n), up to 20 (default 12). Two recursive CALLs per non-base case, with BX/CX saved on the guest stack. Also compiles to standalone Rust/native code. |
| `MZARGS.EXE [text]` | Original relocated MZ argument demo with distinct CS, DS and SS, nonzero entry IP and a near call. Built by `tools/build_mz_demo.py`; also compiles to a standalone native executable. |
| `MANDCYC.COM` | Draws a 320×200 mode 13h Mandelbrot in 2×2 blocks and cycles the VGA DAC palette. Press any key to return to DOS. Requires a 386 and the mode 13h palette implementation. |
| `MANDCGA.COM` | Draws a 320×200 four-colour Mandelbrot in CGA mode 4 (4.12 fixed point, 8086 only) and prints its caption in graphics mode with the BIOS font. `P` switches CGA palette 1/0; any other key returns to text mode and DOS. |
| `MANDVGA.COM` | Draws a 640×480 16-colour Mandelbrot in VGA mode 12h computing every one of its 307,200 pixels (4.12 fixed point, 30 iterations), through the graphics controller (write mode 2, bit mask, latch reads), 8086 only, and prints its caption in the mode's 8×16 text cells. Any key returns to text mode and DOS. |
| `MANDEL.COM` | Draws the Mandelbrot set in 79x24 text characters, using 8.8 fixed point. |
| `MANDANSI.COM` | Draws the original 79x24 fixed-point Mandelbrot with ANSI colours. Requires a 386 and ANSI terminal (or ANSI.SYS in DOS). Also compiles to a standalone native executable through PIL. |
| `TIMEIT.COM [/K] command [arguments]` | `TIMEIT` alone or `TIMEIT /?` shows the usage with every option (exit code 1 without a command, 0 for `/?`). Runs the command through `COMMAND.COM /C` (from COMSPEC), then prints the command with its start time, end time and elapsed time from the DOS clock (INT 21h AH=2Ch, 1/18.2 s steps), with the country's separators (`14.27.05,32` for 358). Ends with the command's exit code, so `IF ERRORLEVEL` still works. `/K` puts Enter in the BIOS keyboard buffer just before the clock starts, so a program that waits for a key when it is done (`TIMEIT /K MANDVGA`) ends by itself and the wait is not timed; a program that reads or flushes the keyboard earlier gets the key there instead. |
| `MANDBBC.COM` | Draws the classic BBC BASIC benchmark Mandelbrot (79x25, 16 iterations, shades `.,'~=+:;*%&$OXB#@`) with the same characters as its floating-point version, using 32-bit integers with 20 fraction bits. Needs a 386. |
| `MANDELG.PAS` | Turbo Pascal 7.0 source ({$N+}, 80387): a 320x200 mode 13h Mandelbrot with a 256-colour palette and INT 33h mouse zoom. Compile it with your own Turbo Pascal (not in the repository). |

`versions.sha256` lists every version of each file here; the launchers use
it to update the copies on your D: drive without touching your own files
(see docs/DRIVE_D.md). After changing a file here, run
`python tools/dos_program_versions.py`.

The `.COM` files are built from the `.asm` sources with NASM:

    nasm -f bin factor.asm -o FACTOR.COM
    nasm -f bin recurfib.asm -o RECURFIB.COM
    nasm -f bin mandel.asm -o MANDEL.COM
    nasm -f bin mandansi.asm -o MANDANSI.COM
    nasm -f bin mandbbc.asm -o MANDBBC.COM
    nasm -f bin mandcga.asm -o MANDCGA.COM
    nasm -f bin mandvga.asm -o MANDVGA.COM
    nasm -f bin timeit.asm -o TIMEIT.COM

`python tools/build_ansi_mandel.py` rebuilds MANDANSI.COM and its NASM source
without an assembler dependency. `--check` verifies both assets.
`python tests/integration/verify_ansi_mandel.py` compares all 1896 coloured cells against
an independent Python reference and Dine, after building standalone Rust.

To run them, mount this folder as a drive:

    python tools/dos_terminal.py --mount programs/dos images/FD14LITE.img::COMMAND.COM

Then at the prompt type `D:`, `FACTOR 30`, `MANDEL` or `TIMEIT MANDEL`. The unit tests run all four
files and check their output.

Run the graphics demo directly with:

    python tools/dos_terminal.py programs/dos/MANDCYC.COM

The first frame takes time to calculate. A key exits after drawing and restores
text mode. The COM file is built from GNU assembler source:

    as --32 programs/dos/MANDCYC.s -o MANDCYC.o
    ld -m elf_i386 -Ttext 0x100 --oformat binary -o programs/dos/MANDCYC.COM MANDCYC.o

Check the frame, palette cycling and keyboard exit with a release build:

    python tests/integration/verify_mandel_cycle.py


`CUBE2.BAS` adapts the user-supplied BASIC cube for CGA SCREEN 2 (640x200,
one-bit pixels). It omits the SCREEN 9 COLOR statement, uses LINE colour 1,
and adjusts the vertical centre and field of view. The BASIC interpreter is
not included. GW-BASIC drew part of its wireframe in both deterministic- and
host-clock tests. Graphics-mode text and scrolling are not fully implemented,
and this is not yet a complete GW-BASIC compatibility claim.

`CUBE2.BAS` is stored with DOS CRLF line endings because GW-BASIC cannot
load the LF-only file. Copy it without converting line endings, then run
`GWBASIC CUBE2.BAS` from the directory containing it.

`SPEAKER.BAS` checks the PC speaker: GW-BASIC's BEEP, SOUND 440,9, PLAY
"C D E F G" and a SOUND sweep, each named on the screen, then SYSTEM back to
DOS. Like `CUBE2.BAS` it is stored with CRLF line endings and the BASIC
interpreter is not included. With GWBASIC.EXE on D: run `GWBASIC D:\PIL\SPEAKER.BAS`
(the launchers copy it to D:\PIL).

Run the CGA demo from the prompt (`D:` then `MANDCGA`) or directly with:

    python tools/dos_terminal.py programs/dos/MANDCGA.COM

Check every pixel, the caption, the palette key and the exit with a release
build:

    python tests/integration/verify_mandel_cga.py

The VGA demo runs the same way (`MANDVGA` at the prompt, or
`python tools/dos_terminal.py programs/dos/MANDVGA.COM`), and
`python tests/integration/verify_mandel_vga.py` checks its four planes pixel by pixel.

## Graphics and DOS compatibility probes

Run the same binaries in direct PILdos, booted FreeDOS, Windows 95 fullscreen
and windowed DOS prompts, and Windows 95 restarted in MS-DOS mode. Redirect
automatic reports to separate DOS files, e.g.:

    VGATEST /A > VGA-PIL.TXT
    DOSPROBE > DOS-PIL.TXT

In the Windows 95 DOS prompt use different filenames. Repeat on an independent
VGA/VBE reference emulator when possible. Windows 95 inside PIL shares the
same underlying emulated hardware and is not an independent hardware oracle.

- `VGATEST.COM` without arguments opens a selection menu. `/A` runs the
  combined unattended CRTC, standard VGA and advertised VBE checks. All runs
  append a transcript to VGATEST.LOG in the current DOS directory; on
  read-only media or a failed write the utility warns and retains console
  output. Redirect output to separate files to compare environments. Mode numbers are hexadecimal but
  dimensions, colour count/depth and pitch are decimal. Each mode is announced
  before the BIOS call and again with the result, including the failed stage.
  `/C` isolates the CRTC index/data, colour/monochrome decode and absent-adapter
  port probes, including 03D1h. Reserved-port values are observations, not an
  assertion that every reference adapter must behave like plain VGA.
- `/G` checks standard VGA modes 04h–06h, 0Dh–0Eh, 10h–13h. `/P` tests just
  the four 16-colour planar modes (0Dh, 0Eh, 10h, 12h), and `/H` isolates
  640x480 16-colour mode 12h, which is the Windows 95 VGA baseline. Each
  standard mode tests every palette index by BIOS pixel write/read, including
  all 256 indices in 13h. `/M` isolates legacy EGA mode 0Fh, which is not yet
  implemented in PIL.
- If mode 100h shows a striped title or isolated dots despite a guest
  pass, check the guest copy. The older 7,074-byte executable deliberately
  drew a stripe and left bank signatures. Refresh `PIL\VGATEST.COM` on
  the transfer drive from this directory before booting the guest.
- `/V` enumerates the actual advertised VBE mode list, validates banked and
  advertised linear mode selection, pitch rejection/readback, zero display
  start, planar aperture access and packed-pixel signatures at both ends
  of every reported 64 KiB bank (up to 128 MiB). After verifying the
  signatures it erases only those test bytes and checks the entire visible
  framebuffer for zero bytes (every plane in planar modes). Unexpected
  contents are retained for visual inspection, not erased to hide corruption.
  The report records Blank framebuffer PASS/FAIL independently. Other bank layouts are
  reported as incomplete; direct physical LFB access is not attempted
  from real mode.
- Every covered manual VGA/VBE mode draws its own mode number, resolution,
  colour count or depth, VBE pitch, guest-check status, full-screen border,
  numbered RGBI sample swatches (two or four on monochrome/CGA), and key
  instructions. Labels are drawn as graphics pixels so they remain visible
  after the mode switch, including VBE packed-pixel modes. Press Enter to
  accept the picture, F to record a visual failure, or Esc to abort. A visual
  rejection fails the run independently of successful guest readback.
  The automatic tests do not pause or require visual judgement. All video
  tests overwrite VRAM intentionally, not ordinary system RAM or disk.
- Exit codes: 0 = covered guest tests passed, 1 = at least one failure or
  incomplete bank test, 2 = abort or invalid option. Every normal exit
  restores mode 03h. A fatal guest/emulator stop cannot restore text mode.
  Guest readback does not establish host scanout correctness; inspect the
  patterns and compare host framebuffer captures separately. The demo CI
  verifier checks the mode-12h guest framebuffer's exact border, 16 samples
  and title glyphs, and verifies that a visual rejection returns nonzero and is appended to
  the persistent log. It also checks the first advertised packed and planar
  VBE modes for a successful blank-framebuffer check after bank tests.
- `DOSPROBE.COM` records DOS version, invalid-handle close and immediate
  extended error, memory allocation limit, one-paragraph allocation/free,
  and the Windows enhanced-mode multiplex query. AX/BX/CX/DX/FLAGS are
  hexadecimal, carry is bit zero. Exit 1 indicates a failed DOS contract;
  version, largest block, register details and Windows presence are
  observations rather than expected identical values in all environments.

Rebuild both original sources with GNU binutils (Linux/WSL):

    as --32 programs/dos/vgatest.s -o vgatest.o
    ld -m elf_i386 -Ttext 0x100 --oformat binary -o programs/dos/VGATEST.COM vgatest.o
    as --32 programs/dos/dosprobe.s -o dosprobe.o
    ld -m elf_i386 -Ttext 0x100 --oformat binary -o programs/dos/DOSPROBE.COM dosprobe.o

See `docs/development/GRAPHICS_COMPATIBILITY.md` for the staged regression
matrix and the criteria for expanding the adapter capabilities.

## Timed VGA Mandelbrot

`MANDVGAT.COM` times the 8086 implementation. `MANDMMX.COM` renders four
pixels at a time using MMX (select CPU 686 in PIL). Both display elapsed
BIOS ticks, about 18.2 per second, before the key wait. The low 16-bit
counter wraps after about an hour. The existing `MANDVGA.COM` and
`MANDANSI.COM` remain the untimed reference programs.

From the repository root, rebuild with NASM and test with a release PIL build.

```sh
nasm -f bin programs/dos/mandvga_t.asm -o programs/dos/MANDVGAT.COM
nasm -f bin programs/dos/mandmmx.asm -o programs/dos/MANDMMX.COM
python tests/integration/verify_mandel_vga.py MANDVGAT.COM
python tests/integration/verify_mandel_vga.py MANDMMX.COM
```

Add `-dNODRAW` and use a separate output filename to measure computation
without pixel writes. The pixel checks require the normal drawing builds.
