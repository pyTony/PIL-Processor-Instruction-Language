# DOS Doom and 3DBench, 10 November 2026

## Native Windows input milestone, 17 November 2026

Issue [#238](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/238)
reports visible gameplay but no held movement in the Rust native window. Its
old route synthesized a make and immediate break for every translated key.
The earlier GUI edge work below applied to the Python frontend/session protocol;
it did not wire the Rust native window's Windows releases.

The native route now joins physical set-1 identity with Windows text translation
in a host-independent state machine. IRQ1 receives separate make/break codes,
including E0 prefixes and repeats; chained BIOS handlers receive one translated
word per make. BIOS-only programs keep down-only text input. Pending input and
paste share one FIFO, with all-or-none extended-code enqueue. Focus loss and
host menus release tracked keys, including modifiers.

Deterministic Rust fixtures cover held/repeated/simultaneous keys, releases,
focus loss, layout changes, AltGr text, controls, host shortcuts, BIOS versus IRQ1
dispatch, and full queues. These are synthetic tests: no new DOOM, EDIT, Turbo
Pascal or other private DOS application pass is claimed by this increment.

### Windows retest

1. Build `cargo build --release --locked`; launch the Rust native console with
   `target/release/pil.exe --dos-console --window --config pildos.conf` (or the
   same configured Retro entry previously used). Verify the executable is this
   build and use the same game installation and options for comparisons.
2. At FreeCOM, type text, hold Backspace, recall commands with arrows, and try
   Ctrl+C, AltGr characters and paste. In EDIT and Turbo Pascal, check typing,
   held navigation, Shift selection, Ctrl/Alt shortcuts, function keys, menus,
   clipboard host shortcuts and normal exit back to the shell.
3. Launch DOOM through the same Retro entry as the original report. Hold each
   configured movement key for several frames; release and verify movement
   stops. Hold two movement keys together, release one, then the other. Repeat
   with Ctrl/Alt/Shift actions. Use the game's configured bindings rather than
   assuming WASD. Repeat from the D: installation that previously stopped at
   word IN 224h; that is a separate reproduction, fixed by merged PR #239.
4. While holding movement, Alt+Tab away, release outside the window and return.
   Verify no stuck movement/modifiers. Repeat with the host right-click menu,
   Shift+F10 and Ctrl+Shift+Enter. Check ordinary shell input after game exit.
5. If movement still fails, use Diagnostics > Save live guest snapshot twice
   while holding and twice after release. Compare CS:IP, PIC/IRQ1 state and host
   pending input. Disable instruction history afterwards to restore speed.
   Record build SHA, launch entry, bindings, exact action and observed result.

### Next smallest Retro milestone

After the native input retest, use merged PR #237 snapshots to diagnose the
reported Wolfenstein black-screen/polling loop before choosing a CPU, VGA or
service fix. Require a reproducible trace and an original regression fixture.
Issue #216 still tracks digital audio validation; word mixer I/O #239 does not
prove full audio compatibility. OPL music remains separate. See [Turbo C++ 3 startup](#turbo-c-3-startup-234)
for the DOS loader changes and FreeCOM retest.
CI modularization is in separate PR #243; this change does not alter workflows
or the recently refreshed README status.

## Original 10 November increment

This increment uses the ordinary release interpreter, without shadow/native
program substitutions. The user's game executables and WAD/data files are
local inputs, not repository fixtures. No game assets or ROMs are distributed.

## Reproduction

Build with `cargo build --release --locked`. Run from the game directory or
mount that directory so the executable can find its data:

```powershell
python tools/dos_terminal.py --engine target/release/pil.exe --mount games/doom --args '-nosound -nomusic -warp 1 1 -skill 3' games/doom/DOOM.EXE
python tools/dos_terminal.py --engine target/release/pil.exe --mount games/3dbench games/3dbench/3DBENCH.EXE
```

The DOS terminal enables the host clock for PIT interrupts. In a scripted
`Session`, explicitly send `clock 0`. `tests/integration/verify_dos_games.py` makes private
temporary copies, enables that clock and checks for changing graphics frames.
Its frame check is a smoke test, not a benchmark-score oracle.

## Observed local results

- Doom v1.9 shareware, DOS/4GW: initializes an 8 MiB zone and renders gameplay
  with `-timedemo demo3 -nosound -nomusic`. It ran 996 million guest steps
  without a service stop in a bounded run, with changing frame hashes.
  A separate `-warp 1 1 -skill 3 -nosound -nomusic` run opens the Doom menu
  after ESC, verifying guest keyboard IRQ1 handling. No completed timedemo
  time/FPS or sound output is claimed.
- Superscape 3DBench 1.0: renders its animated 3D scene and continuously displays
  a score; 4.4 frames/sec was visible in one capture. The bounded run continued
  for more than 840 million guest steps without a service stop. This score is
  emulator/host dependent and is not a physical 386 cycle estimate.
- 680 Rust tests passed, 2 ignored; the additional generated ENTER test passed
  separately. Full-state generated/interpreter comparisons remain in the suite.

## Fixes and limits

AH3F validates the returned short-read span rather than all of requested CX;
a genuinely crossing returned span fails with DOS error 5 without advancing
the file. Absent INT15/BF extender probes fail without resident signatures.
16 MiB physical RAM is separate from the 640 KiB DOS allocation arena; AH88
and CMOS agree on 15 MiB extended memory, with A20 initially disabled. No
XMS driver is supplied.

PIC timer/keyboard interrupts use the protected IDT after PE, keeping IF,
SS/STI inhibition, masks and EOI. Port instructions accept operand/address/
segment prefixes within 15 bytes and reject unimplemented dword device I/O.
VGA 320x200 scanout supports the chain-4 to unchained transition, plane masks
and CRTC page starts. Other VGA resolutions/timing changes remain unsupported.
Only motor-off floppy digital-output writes are accepted; disk commands are
not simulated.

ENTER probes write access at the final SP byte. Hand-computed paging/SS
expectations and a compiled generated-Rust test check rollback, retry and the
absence of a real store. The local test386 HEX ROM still stops at POST 1Ah;
this increment does not claim a full ROM pass or task switching.


## Exit fixes, 0.37.0-alpha.2

Both local games now return to a FreeCOM `D:\>` prompt with no service stop.
The parent session reaches `waiting_input` after the child finishes.
3DBench exits on ESC; Doom exits via ESC, Q, Enter, Y.

Doom needed BIOS INT1A/AH02 (BCD time); AH04 (BCD date) uses the same
session RTC. Each call samples the clock once, preserves other registers
and flag bits, defines/clears CF, and does not mutate the clock or BDA.
The daylight-saving return byte is 0; the configured clock offset supplies
local time. RTC set/alarm calls remain outside this increment.

3DBench's INT09 handler samples a pressed-key table. An atomic make/break
pair was cleared before the main loop could observe the key. GUI key-down
and key-up are now separate IRQ1 events, including in the headless graphics
window. Focus loss releases held keys. The BIOS console and older engines
keep the legacy `key ASCII SCAN` path. New engines advertise `key_edges`
and the currently active `raw_keyboard` path; scripts may use
`keydown ASCII SCAN` and `keyup ASCII SCAN`. A synthetic guest reproduces
the original missed-ESC bug and exits through the new session protocol.

Validation: 685 Rust tests pass (2 ignored); 37 frontend tests pass.
Private game runs reach Exit(0) directly and return to FreeCOM under EXEC.
Game data and the diagnostic binaries remain local and are not fixtures.

## Turbo C++ 3 startup (#234)

### Reproduction and retest

Use a fresh FreeCOM session from FreeDOS 1.4 Lite and mount a writable
folder as E: with the installation under `APP\TC3`. Keep the supplied DOS
extender files alongside the executables. From FreeCOM run

```dos
E:
CD \APP\TC3
BIN\TC
```

The working drive needs room for a swap file. Launching from the read-only
image can give a separate disk-full error. Use DOS EXEC through FreeCOM
for these MZ stubs. The standalone importer rejects NE containers.

Before the fix, EXEC returned DOS error 8 and FreeCOM displayed
“Allocation of DOS memory failed.” With the Linux release build using
`compact-interpreter`, the IDE reached its menu with the session mouse
both off and on. Alt+F opened File, Esc closed it and Alt+X returned to
the same prompt. In separate sessions, `BIN\TCC` and `BIN\TLINK` printed
their version and usage. `BIN\TCC -c X.C` compiled a single function
`int square(int n) { return n * n; }` into a 212-byte `X.OBJ` with `_square`.
FreeDOS MEM reported a largest executable block of 587,472 bytes in
a fresh session.

To repeat the compile, link and run check, put the following in `HI.CPP`
in the installation directory. The test used the supplied headers and
small-model runtime libraries.

```cpp
#include <stdio.h>
int main() { puts("Hello PIL"); return 0; }
```

```dos
SET PATH=E:\APP\TC3\BIN
BIN\TCC -IINCLUDE -LLIB HI.CPP
HI
```

The compiler invoked Turbo Link 5.0. The resulting 4,952-byte executable
printed `Hello PIL` and returned to FreeCOM. Turbo Pascal and Windows
builds were untested.

| External test input | SHA-256 |
| --- | --- |
| FD14LITE.img | f539d456b792594bc3ca59d4e0f4c23d4f1fee73370c1390b2da245400718d36 |
| TC.EXE | 82ebe38765c44cc5e84d7d1a8c68dd2375f21fcbed5c64f502c1a56162621e4a |
| TCC.EXE | 2548e4ba9c88b280f5348d9c19bf8ad5b354c581bffab91f78cbce3b55b8425d |

### Missing headers when compiling FIGDEMO.CPP

If the IDE opens the source but reports that it cannot open FIGURES.H,
GRAPHICS.H and CONIO.H, check **Options → Directories**. A copied IDE
configuration can still point at an earlier installation on C:. Opening
a source file from EXAMPLES while running the IDE from BIN can also leave
the example's local header outside the search path.

For an installation under `\APP\TC` on the current DOS drive, use these
settings. Adapt the root to the installation and add the drive letter
to each path if the working drive can change.

| IDE field | DOS path |
| --- | --- |
| Include Directories | `\APP\TC\INCLUDE;\APP\TC\EXAMPLES` |
| Library Directories | `\APP\TC\LIB` |
| Output Directory | `\APP\TC\EXAMPLES` (must be writable) |
| Source Directories | `\APP\TC\EXAMPLES` |

Confirm that FIGURES.H exists in EXAMPLES and the other two headers
exist in INCLUDE. Choose **OK**, then **Options → Save**. Press **Alt+F9**
to compile again. Resolve the header errors before investigating a
subsequent “Type name expected” on the declaration that uses Circle.

### Undefined symbols when linking FIGDEMO.EXE

If compilation succeeds but the linker reports missing symbols, check
both sets of inputs. The library directory tells the linker where to
look. The project options determine which libraries it uses.

| Missing symbols | Required input |
| --- | --- |
| `Circle::Circle(int,int,int)`, `Point::Drag(int)` | FIGURES.CPP or a matching FIGURES.OBJ |
| `_initgraph`, `_closegraph`, `_setcolor`, `_arc`, `_getbkcolor`, `_getcolor` | GRAPHICS.LIB |

1. Select **Project → Open project**. Open the supplied project if present
   or type `\APP\TC\EXAMPLES\FIGDEMO.PRJ` to create one.
2. In the Project window, use **Ins** or **Project → Add item** to add
   `FIGDEMO.CPP` and `FIGURES.CPP` if missing. If the example supplies
   `FIGURES.OBJ` instead, add that file once. Choose **Done**.
3. Under **Options → Linker → Libraries**, check **Graphics library**
   and leave **Standard Run Time** enabled. Confirm the directory settings
   in the open project.
4. Choose **Compile → Build all**. Use **F9** for subsequent makes.
   Keep the BGI driver available at the path passed to `initgraph`.

If Dine stops at INT 21h AH=1Ch while opening a project, use a build with
drive allocation information support or build from FreeCOM. For example,
on drive E: with the example sources in EXAMPLES, run

```dos
CD \APP\TC\EXAMPLES
SET PATH=E:\APP\TC\BIN;%PATH%
TCC -IE:\APP\TC\INCLUDE -LE:\APP\TC\LIB FIGDEMO.CPP FIGURES.CPP GRAPHICS.LIB
```

Substitute the actual drive and installation root. Use FIGURES.OBJ in
place of FIGURES.CPP if that is the supplied implementation.

A two-file graphics test with the IDE running from BIN reproduced all
three header errors. After correcting the directories and adding DOS
drive allocation support, the IDE created a project, compiled both files
and linked with zero errors and warnings. The executable ran in FreeCOM.
The test used original sample code in place of Borland's FIGDEMO sources.

### Returning from FIGDEMO to the IDE

In the Windows-host session, the linked BGI demo could draw and run.
The executable returned to FreeCOM when invoked directly, but on exit
from the IDE launch path Dine stopped at INT 21h with AX=4401h, BX=0004h
and DX=FF98h. This is a set-device-information request, not a graphics call.

The IOCTL dispatcher now returns a DOS error for malformed device data
or a closed or unsupported handle instead of stopping the session.
The synthetic regression exercises the captured registers through INT 21h.
For the real demo, run `FIGDEMO.EXE` both from the DOS prompt and from
the IDE. Press Enter to advance from the arc to the circle, then Enter
again to exit. Verify that each launch returns to its own prompt or IDE.

### Why the allocation failed

Dine counted the entire 1,263,536-byte file against conventional memory.
The [FreeDOS loader](https://github.com/FDOS/kernel/blob/master/kernel/task.c)
computes the resident size in 16-bit paragraphs. Of 2,468 declared pages,
420 remain after wrapping. Subtracting the 512-byte header leaves 214,528
bytes for the initial module. The extender reads further segments from
the original file. Dine still checks the full declared size before loading.

Once the child could start, three more dependencies became visible.

- EXEC reserves space for the environment's count and pathname, matching
  FreeDOS ChildEnv. Short paths had left a hole below the shell where the
  extender allocated an interrupt handler outside the code window.
- INT 21h AH=31h resizes the resident PSP block. Releasing the extender's
  other blocks let a later allocation overwrite live data. Discarding open
  files across AH=50h switches also caused seek error 6 during segment loads.
- The extender reflects INT 33h through the IVT even with no mouse driver.
  DOS sessions now supply a callable absent-driver response. The IDE also
  reads enhanced keyboard shift flags via INT 16h AH=12h.

The supplied guest extender handles protected mode. INT 2Fh AX=1687h
remains unclaimed. The automated fixtures use original synthetic inputs.

### Capturing a regression

Set `$env:PIL_SERVICE_TRACE = '1'` in PowerShell before starting the native
DOS console. Run `BIN\TC` and `BIN\TCC` separately from fresh FreeCOM sessions
in the same installation directory. Save a snapshot at the failure prompt
before running any other commands. The console also appends a snapshot to
`PILdos-snapshots.jsonl` on exit or stop. Remove the setting afterwards with
`Remove-Item Env:PIL_SERVICE_TRACE`.

Inspect `service_trace.memory_calls`. It retains the last 128 serviced DOS
allocate/free/resize calls (INT 21h AH=48h–4Ah) and DPMI/XMS probes (INT 2Fh
AX=1687h, 4300h, 4310h) independently of the general 256-call history.
Guest interrupt handlers that bypass the shim are outside this trace.

- Match hexadecimal PSP and CS:IP location to the failing child. Registers
  are decimal. Use the sequence number to correlate with the general history.
- Check `completed` first. A monitor stop has no valid service result.
  For completed DOS calls, inspect carry and returned AX. Compare input BX
  to returned BX on error 8. A request for 65535 paragraphs can be a size
  query. Look for the following allocation and its result.
- `largest_free_paragraphs` is the largest coalesced free block eligible
  under the current strategy after the call, or null for an unreadable MCB
  chain. Multiply by 16 for bytes. Resize capacity also depends on the
  block at ES and adjacent space.
- Multiplex probes can preserve incoming carry. Unchanged AX=1687h indicates
  no host claimed that check. AL=80h on 4300h indicates XMS availability.
  Neither observation establishes why the loader exits.

Two separate startup compatibility cases have synthetic regression coverage.
AX=5900h accepts BX=3030h (ASCII zeroes observed in COMMAND.COM) and returns
the same saved error as BX=0. Other unsupported selectors still stop.
INT 2Fh AX=CAFEh with BX=0 passes through unchanged when no resident handler
claims the THELP 3.0 check. This does not install a resident service.
