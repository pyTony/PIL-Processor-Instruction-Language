# DOS console in Rust: `pil --dos-console`

For Android/Termux graphics without X11 or Tk, see the
[native Dine Display viewer](DINE_DISPLAY.md) or optional
[loopback browser interface](TERMUX_WEB.md); both use existing PIL/Dine
execution rather than an alternative CPU engine.

## Native Windows held keys

The Rust native window forwards physical key-down and key-up independently.
Alphanumeric keys, arrows, function keys and modifiers stay down until released;
extended keys retain their E0 scan-code prefix. Host repeats produce additional
makes. The layout-translated character supplies a BIOS word on each make, so
guest IRQ1 handlers that chain to BIOS retain text entry. With no guest keyboard
handler, only translated down events enter the BIOS ring. Releases and modifier
edges do not type extra characters. Queue pressure retries events in order.
That direct BIOS-input path also updates the Shift/Ctrl/Alt bits at 0040:0017,
so INT 16h/AH=02h sees held modifiers even without a guest INT 09h handler.
Focus-loss releases clear those bits through the same shared BIOS logic.

Focus loss, window closure and opening the host menu release held guest keys.
Copy/paste, Shift+Insert, Shift+F10, the context-menu key, Ctrl+Shift+Enter and
Ctrl+Shift+F1..F4 keep their host functions. Paste remains a sequence of taps.
In standalone PILdos, the Win32 frontend recognizes the paired synthetic
left-Ctrl/right-Alt sequence of AltGr and filters those modifier edges, while
retaining the translated character. Booted PC guests keep physical modifiers
for their own layout drivers. Genuine unpaired Ctrl/Alt remain unchanged.
Windows translation still supplies AltGr and dead-key text; physical identity
does not change when a modifier is released first. Pause's E1 sequence and
Print Screen's multi-code hardware sequence are outside this input increment.
Terminal input still uses taps where the terminal supplies no reliable releases.

See the [Retro retest checklist](https://github.com/pyTony/PIL-Processor-Instruction-Language/blob/dev/docs/development/DOS_GAMES.md#native-windows-input-milestone-17-november-2026)
for interactive validation and the next diagnostic milestone.

### Guest shortcuts and mouse capture

Press **Menu** (the context-menu key) to open the host controls. On Windows
this also releases a captured mouse. Press **Esc** to dismiss the menu and
leave the mouse free. Hold **Shift** and drag with the left button to
select text while the mouse is free. Press **Ctrl+Shift+C** to copy it.
A plain click inside the console recaptures the mouse. **Ctrl+Alt**
remains available to the guest. On keyboards without Menu, use
**Shift+right-click** or **Shift+F10**.

In a booted PC window, **Menu > Send to guest** sends one complete key
combination directly to the guest keyboard. No global keyboard lock is
needed. The following overlaps matter when running Windows 95 on Windows.

| Keys | Physical shortcut on the host | Send to guest action in Windows 95 |
|---|---|---|
| Alt+Tab, Alt+Shift+Tab, Alt+Esc | Switch guest applications while the booted PC window is focused (Windows host) | Switch guest applications |
| Ctrl+Esc | Open host Start | Open guest Start |
| Windows key | Open guest Start while the booted PC window is focused (Windows host) | Use Ctrl+Esc as fallback |
| Ctrl+Tab | Forward to the guest | Not needed |
| Alt+Space | May open the host window menu | Open the guest window menu |
| Shift+F10 | Open Dine controls | Open the guest context menu |
| Shift+Insert | Paste the host clipboard | Paste from the guest clipboard |
| Alt+F4 | Sent to the guest in the interactive window | Close the active guest window |
| Ctrl+Alt+Del | Open the host security screen | Show Close Program or restart the guest |

Use **Ctrl+Alt+Del** with care. Its effect depends on the boot stage and a
second press can restart the guest. On Windows, the focused booted PC
console captures left/right Windows keys as enhanced PC keyboard edges,
and Alt+Tab, Alt+Shift+Tab and Alt+Esc as ordinary physical key chords.
The host retains Ctrl+Esc and Ctrl+Alt+Del, as well as normal shell shortcuts
outside the active guest. If the host denies keyboard-hook installation,
use **Send to guest** for switching and Start.

## Startup, shortcuts and redirected input

`pil --dos-text` selects the Rust terminal console (`--dos-console --tty`).
With no program argument, both commands use startup from `pildos.conf`,
`PILDOS_CONFIG`, or `--config FILE`. They honor configured drives, country,
command tail, `fpu`, `mouse`, `ansi` and `utc_offset` (hours or +HH:MM, as in the setup editor).
Explicit command-line options override these defaults. Configured arguments
belong to configured startup; an explicitly named program starts with an empty
tail unless `--args` is given.

```powershell
.\target\release\pil.exe --dos-text --mouse --fpu 80387 --mount driveD images/FD14LITE.img::COMMAND.COM
```

On Windows, terminal mode opens the existing separate graphics window when
needed; `--rust-graphics` is accepted as an alias for `--tty`. No Python process
is involved. `tools/PILdos.vbs --rust-text` and `sh tools/PILdos.sh --rust-text` use this route,
forwarding remaining options. `PILDOS_ENGINE` selects another executable;
otherwise the shortcuts use `target/release/pil`. Default desktop launchers can run without Python.
Use `--python` to select the optional Tk terminal. Existing `headless`, `com1`, `shell`,
`engine` and `rust_graphics` config flags belong to the Python
frontend; Rust text mode already supplies a terminal and native Windows graphics.

When the program ends or the session stops, the window (or the terminal's
alternate screen) closes and the console prints the program's last four
screen lines with text, then `DOS program ended: exit code N` (or the stop
reason), on standard output (so `> file` keeps it). So a program that ends at once, such as GW-BASIC
given a file it cannot find, still shows its message ("File not found").
Closing the window or Ctrl+] prints only the closing line.

When terminal-mode stdin or stdout is redirected, the Rust console uses a
UTF-8 transcript and line-buffered input. `--plain` or `DINE_TEXT=headless`
forces this mode. Typed text becomes CP437 BIOS keys, CRLF/LF becomes Enter,
and keys remain pending when the BIOS queue fills. Unrepresentable input, input
lines above 4096 UTF-8 bytes, and EOF during a guest read are explicit errors.
DOS output controls other than CR/LF/TAB are escaped, so guest escapes cannot
operate the host terminal. Transcript mode does not display direct VRAM or BIOS
drawings, graphics, or mouse input. Interactive mode still reads the shared screen.
`DINE_TEXT=terminal` requires terminal stdin/stdout; `auto` is the default.
[DINE_TEXT=viewer](DINE_DISPLAY.md) connects a local Android viewer (directly in Termux, or from a PC over `adb reverse`).

The Dine shared-library entry point uses this same I/O adapter, in terminal or
transcript mode. It no longer discards typed lines and sends only Enter. Host
keyboard polling uses Crossterm on the execution thread, with no detached stdin
reader left after the caller returns/unloads the library. Raw input mode, Windows
output mode and the alternate screen are restored on return and unwind. The
existing BIOS mapping, ANSI screen renderer and guest ANSI driver are reused;
no second guest ANSI parser or per-program runtime is generated. Both
interpreter and backend sessions use the same boundary.

Physical held-key/modifier state and Ctrl+Break delivery depend on what the host
terminal reports. Blink, custom fonts/palettes and COM1-only/TCP
console routing retain the limitations listed below. The Python serial frontend
remains available for COM1/CTTY COM1 applications.

`pil --dos-console` runs a DOS session in the `pil` process and is its
keyboard and screen. It needs no Python and no Tk. It uses the same session
as `--dos-session`: the same drives, `--config`, `--mount`, `--args`, `--fpu`
and stop log. Nothing in it depends on which program runs.

```text
pil --dos-console [--tty|--window] [--mouse] [--ansi] [--mhz MHz|max] [--host-pointer auto|show|hide] [--speaker-volume 0..100] [--country 1|358]
                  [--utc-offset SECONDS] [--config FILE] [--mount HOST_FOLDER]
                  [--args COMMAND_LINE] [--fpu none|80387] [PROGRAM]
```

PROGRAM is a .COM or .EXE file, or `IMAGE.img::INNER_PATH`, as in
`--dos-session`. Without it, the configuration's `program` and `args` start
(docs/DOS_CONFIG.md). The configuration's `fpu`, `mouse`, `ansi`,
`utc_offset` and `host_pointer` apply in both cases unless an option overrides them. For a
setup screen that edits the configuration and starts it, see `pil --pildos`
in [DOS_CONFIG.md](DOS_CONFIG.md).

| Option | Effect |
|---|---|
| `--tty` | Use the host terminal. This is the default except on Windows. |
| `--cdrom ISO` | Attach one read-only ISO 9660 CD to a hard disk (`--boot-hd DISK`) or floppy (`--boot IMAGE`) boot. See [booting with the installation CD](DOS_CONFIG.md#sharing-d-with-a-booted-guest). |
| `--window` | Use a window: Win32 on Windows (the default there), or on Linux and Termux:X11 an X11 window, in a build made with `--features x11` ([below](#linux-and-termuxx11-window)). Without the feature it works only on Windows. |
| `--mouse` | Install the INT 33h driver, like `mouse on` in a session. Without it no mouse is offered. |
| `--host-pointer` | The host pointer over the window: `auto` (default) hides it while the program's INT 33h cursor is shown, `show` never hides it, `hide` always does. It changes at the pointer's next move. |
| `--speaker-volume` | PC speaker volume `0..100`, `0` silent; default `speaker_volume` from the configuration, else 5. |
| `--ansi` | Load the ANSI.SYS-style CON driver. |
| `--country` | Set the DOS country: 1 or 358 (Finland). |
| `--utc-offset` | Set the DOS clock's offset from UTC, in seconds. The default is the host's time zone. |

## Keys

The console turns each host key into the word the IBM AT BIOS stores, with
the scan code in the high byte and ASCII in the low byte. Ctrl, Alt and
Shift give the BIOS variants of F1-F12, the arrows, the editing block, Tab,
Enter and Backspace. The word goes into the BIOS keyboard ring. When the
program owns INT 09h, the key arrives through IRQ1 instead, as it does with
`--dos-session`.

Line editing and history therefore belong to the program itself. FreeCOM's
arrow keys, command recall and Ctrl+C work as they do on a PC. The headless
Tk terminal's COM1 route (issue #178) dropped these keys; this route keeps
them.

Letters outside ASCII are entered as the host layout types them (for
example ä, ö and å) and stored in code page 437. Ä, Ö and Å take the scan
codes of the keys they sit on in the Nordic layouts. AltGr characters
(@, \, |, {, [, ], } and $ on a Finnish keyboard) type plainly in both front
ends; Windows reports AltGr as Ctrl+Alt with the character, and that is not
taken as a Ctrl or Alt combination, so AltGr+9 gives ] rather than ending a
terminal session.

| Front end | Ctrl+Break | Ending the console |
|---|---|---|
| Terminal | On Windows, Ctrl+Break. In a Unix terminal, Ctrl+C reaches DOS as 2E03h; there is no separate Break key. | Ctrl+] |
| Window | Ctrl+Break | Use the host title-bar Close button. Alt+F4 is sent to the interactive guest. |

## Screen

| Front end | Text modes | Graphics modes |
|---|---|---|
| `--tty` | Each changed row is redrawn on the terminal's alternate screen, in the 16 CGA colours, with the IBM PC glyphs (CP437 and the symbols for 00h-1Fh). The cursor follows the BIOS cursor and hides when the BIOS cursor is off. | On Windows a window opens. It shows the same frames as `--window` and also takes keys. On Linux/Termux the existing CGA/EGA/VGA framebuffer is sampled into ANSI true-colour Unicode half-blocks (`▀`) in the terminal; keyboard input remains available there. This is a reduced-resolution preview; for the full picture in a window on Linux or Termux use `--window` ([X11 window](#linux-and-termuxx11-window)). |
| `--window` | The page is drawn as a VGA shows it: 9x16 cells, 720x400 for 80 columns (40 columns are drawn 360 wide and doubled), with Dine's own 8x16 font (src/dos_font8x16.txt). The ninth column is the background, except that C0h-DFh repeat their eighth column so lines join. The BIOS cursor blinks at its shape; the BIOS default 6-7 becomes lines 13-14, as the VGA BIOS scales it. | Drawn from the same scanout as the GDI preview: CGA 4/5/6, EGA/VGA 0Dh/0Eh/10h/12h and 13h. |

The console opens at **2×** when it fits the work area, otherwise **1×**.
It follows changes in guest resolution while the window stays at its
automatic size. For example, on a desktop with enough room, switching from
720×400 boot text to 640×480 graphics changes the picture from 1440×800
to 1280×960. The guest video mode stays under guest control.
Set `DINE_WINDOW_SCALE` to an integer from `1` through `8` to choose the
initial and automatic scale.

After manual resizing or maximizing, the picture uses the largest whole
multiple that fits, centered with black borders. Only a client area smaller
than the native picture triggers proportional downscaling.

Mouse motion and the three buttons scale to the program's virtual
coordinates over the picture.

## Python/Tk window refresh

The legacy Python/Tk DOS window (including Termux:X11 when using the Python
frontend) requests and presents a new frame at most 60 times per second.
Buffered guest execution, keyboard/mouse handling and COM1/audio polling run
independently of that presentation schedule. Identical graphics frames are
not converted to a new Tk image; slow transfers do not cause catch-up bursts.
Guest VGA timing is unchanged.

For comparable performance tests, select the same release executable in
both frontends (the Python engine finder otherwise picks the most recently
modified build, which may be a debug binary):

```sh
python tools/dos_terminal.py --engine target/release/pil --auto-graphics-key programs/dos/MANDVGA.COM
```

The Python/Tk and native Rust X11 windows are different frontends. For the
native Rust X11 window use the following section.

## Linux and Termux:X11 window

`pil --dos-console --window` opens an X11 window on Linux and on Android
with Termux:X11, for a DOS program and for a booted machine alike (Linux,
see [BOOT.md](https://github.com/pyTony/PIL-Processor-Instruction-Language/blob/dev/docs/BOOT.md)). The window is the same one as on Windows: the text
page at VGA resolution, the VGA and svgalib graphics modes from the live
registers, whole-number scaling, selection and copy/paste, the DOS mouse. It
is a pure Rust X11 client (no libX11), built with a Cargo feature so that
the usual build stays free of it:

```sh
cargo build --release --locked --features x11
# Termux: pkg install x11-repo termux-x11-nightly, open the Termux:X11 app, then
termux-x11 :0 &
export DISPLAY=:0
./target/release/pil --dos-console --window --boot IMAGE --hd-image DISK
```

`DISPLAY` names the server (`:0` if it is not set). Termux keeps the server's
socket under `$TMPDIR`, which the window looks in too. The window needs a
24-bit TrueColor screen, as Termux:X11 and Xorg give.

Keys reach a booted machine as the physical keys they are: X key codes map to
set-1 scan codes (E0h for the cursor block, right Ctrl/Alt, keypad Enter and
Divide), Shift, Ctrl and Alt go down and up on their own, and a held key
repeats makes with one break at the end. The guest's own keymap decides
what each key types (`--guest-keymap`). Dine's DOS gets BIOS words from the
same keys, from the X layout (AltGr third level included).

Copy and paste use `termux-clipboard-get`/`-set` (Termux:API), `wl-copy`,
`xclip` or `xsel`, whichever is installed; without one, copy does nothing and
paste types nothing. Right-click, Shift+right-click, the Menu key, Shift+F10,
Ctrl+Shift+M, or Ctrl+Shift+Enter opens the host popup menu (Clipboard,
Drive A:/B: disk swap and clipboard mount, Mouse pointer, Diagnostics/live
snapshot; Windows-only Explorer file/folder picker dialogs are omitted). Sound
is as with `--tty`.

## Create a floppy image

Use **Ctrl+Shift+M → Drive A: or B: → New blank floppy** to choose a
capacity and filename. A booted PC writes directly to the new image.
See [blank floppy formats and X11 input](DOS_INSTALL_MEDIA.md#create-a-blank-floppy).

## Capture scrolling text

In a VGA text console, open the host menu with **Menu** and choose
**Diagnostics > Start text capture**. Run a command such as `dmesg`
directly. Wait for the prompt to return, then choose **Diagnostics >
Stop text capture**. **Ctrl+Shift+F11** toggles the same capture in a
window or an interactive `--tty` terminal that forwards the shortcut.

PIL creates a new UTF-8 file named `PILdos-text-PID-TIMESTAMP.txt` in
its working directory. It saves rows as they scroll off the top and
writes the remaining screen when you stop capture or close the session
normally. The file can include earlier text from the starting screen.
Run `clear` before starting if you want a clean transcript. Check the
file for private information before sharing it.

Capture samples VGA character cells using the same CP437 mapping as
clipboard copy. It preserves screen wrapping, trims trailing spaces and
skips graphics modes. Sampling can slow execution. Full-screen redraws,
identical scrolling rows and output that disappears between samples can
produce missing or repeated lines. For an exact byte stream, use guest
file redirection if available.

## Capture guest COM1 diagnostics

The Rust window and interactive terminal can save raw bytes sent by the
guest's emulated COM1 UART. Set the environment variable `PIL_COM1_LOG=1`
before launching PIL (the launched process must inherit it); unset it to
return to the usual discard behavior. For example, in PowerShell:

```powershell
$env:PIL_COM1_LOG = '1'
.\target\release\pil.exe --dos-console --window --boot images\guest.iso
Remove-Item Env:PIL_COM1_LOG
```

Use the normal guest boot arguments and select a guest serial-debug mode
if available. A new `PILdos-com1-TIMESTAMP-PID.log` is created in the
current working directory for each interactive session, never overwriting
an existing file. The byte stream is available during boot and at normal
stop or close, including non-UTF-8 data and original line endings. This
captures transmitted data, not UART divisor writes, loopback traffic, direct host
keyboard input, or VGA output. It does not configure the guest's debug
settings and does not change the UART or mouse emulation. If the file
cannot be written, the console reports the error and the guest continues.
Review the capture for private guest data before sharing it.

Headless `--boot-probe` already includes the COM1 output in its report;
the option here is for the interactive Rust console.

## Copy and paste (window)

In the window a left drag selects character cells in reading order, shown
inverted, and Ctrl+Shift+C copies the selection (the whole screen without
one) to the Windows clipboard as Unicode text, lines ending in CR LF and
without trailing blanks. Ctrl+Shift+V or Shift+Insert types the clipboard:
line ends become Enter, characters outside code page 437 are left out.
For a booted guest, choose **Clipboard → Cancel paste** in the host menu
to discard characters still waiting to be typed. A character already in
progress finishes, including its key releases. Physical keys stay queued.
A normal key press clears the selection. Modifier keys and key releases
preserve it, so you can release Shift before copying. Plain Ctrl+C and
Ctrl+V still reach DOS.
Right-click opens the host menu when the guest mouse is inactive;
Shift+right-click or Ctrl+Shift+M opens it even with a DOS mouse driver.
The menu includes clipboard commands and drive/media controls; see
[multi-disk installation media](DOS_INSTALL_MEDIA.md).

### Boot stalls and the CPU profile

Use the same CPU and memory settings for installation and hard disk startup.
For example, if the installer ran with `--cpu 486dx --ram 256`, keep those
options when changing from `--boot` to `--boot-hd`. Without a CPU selection
on the command line or in the configuration, PIL uses the 386 profile.
The CPU speed menu controls pacing only. Check `cpu_model` in the snapshot
or stop log to confirm the instruction set in use.

During a real-mode disk boot, an invalid opcode (`#UD`) with the original
BIOS INT 06h return stub now stops at the faulting instruction. Returning
through that stub would retry the same instruction forever. The stop log
includes the instruction bytes, stack words and recent control transfers.
Check how execution reached the address before concluding that a missing
instruction caused the failure. Guest-installed handlers can still handle
CPU probes.

The host menu's Ctrl+Alt+Del sends guest keystrokes. When interrupts are
disabled, the keyboard IRQ can remain queued. This shortcut cannot force
a hardware reset.

### Live guest diagnostics (Windows host menu)

If a DOS program shows a black screen or stops responding but the Dine host
menu still opens, use **Diagnostics > Save live guest snapshot**. The menu is
available with right-click when the guest mouse is inactive, or with
Shift+right-click or Ctrl+Shift+M. It does not require the guest to exit or
raise an exception.

To switch the performance monitor on or off, press **Ctrl+Shift+M** and choose **Diagnostics >
Toggle live performance monitor (title + CSV)**. The title updates about
once a second while the guest runs. The Input field shows mean and maximum
milliseconds from the oldest forwarded input in a burst to the next frame
submission. A dash pair means no sample completed that interval. Pending
input carries over. The next frame may precede the guest's visible response.

For example, `HD0 W | CD R` means the
first fixed disk received writes and the CD was read during the last
interval. `HD1` is the second fixed disk. `RW` means both reads and writes,
and `-` means no traffic was detected. Only attached drives appear.
These indicators use the guest disk counters from live snapshots. An idle
interval can occur during decompression or other work in memory.

`Msteps/s avg` shows millions of machine steps per second over the last
five completed intervals (about five seconds). It updates once per interval,
using total steps divided by total wall time. It starts with the first
available sample and resets after a pause, host menu, speed change or
monitor restart. Disk indicators and percentages show the latest interval.
The title shows only timing shares of at least 5%. This fixed threshold
hides small values and does not diagnose a fault. For example, a title may
show `run 91% draw 5%` while the CSV also records 2% file and 2% other.
Native, block and decode statistics remain available in the CSV.
At **CPU speed > Max (unlimited)**, `cap` should stay at zero. Compare
several slow and fast samples during the same operation.

| Title field | Share of the interval |
| --- | --- |
| `run` | Guest execution and device emulation, excluding timed disk file operations |
| `file` | Synchronous reads and writes to host disk image files, including lock and seek time |
| `draw` | Preparing and presenting the console frame on the emulation thread |
| `cap` | Sleeping to enforce the configured speed limit |
| `wait` | Waiting for input or a timer when the guest is idle |
| `other` | Remaining time, including event processing, audio and text capture |

These rounded percentages measure elapsed time, including host scheduling
delays. A memory-backed CD can show `CD R` with `file 0%`. The CSV
`decode_pct` figure is the decode cache hit rate. It does not measure time.
Opening the host menu or pausing discards the partial interval.

#### Save and graph a performance run

The graphical PIL Launcher starts the monitor on Fresh start and Resume.
Select **Performance graphs…** beside **Snapshots** to view a running or
saved session in your browser. Open the graph again for updated samples.
Set `PIL_PERF_LOG=0` before launching to opt out. Direct console runs
start with the monitor off unless you set `PIL_PERF_LOG=1`.

Each time you enable the monitor, PIL creates
`PILdos-perf-TIMESTAMP-PID.csv` in its **current working directory**.
The window briefly shows the full path and PIL also prints it to stderr.
The header appears immediately. Each completed sample adds one row, so
you can read the file during Setup. Toggle the monitor off to close it.
A write error leaves the title monitor running. Builds with the older
“window title” menu item do not write CSV.

From that directory, graph the newest log with Python 3 and open the SVG
in a browser. In PowerShell, run

```powershell
$graph = python .\tools\plot_perf.py
if ($LASTEXITCODE -eq 0) { Start-Process $graph }
```

You can also pass a specific CSV path. Rerunning the script replaces
the SVG beside the CSV. The first three plots show current and smoothed speed,
elapsed time shares and disk throughput. Gaps mark unsampled time.
The CSV also records CPU statistics and CS:IP. Disk columns
count bytes per interval. Empty cells indicate unavailable values.

New logs add window counters for Windows and X11. The graph adds panels
when frame and input samples are available. Terminal-only sessions have
zero window counts. Previous CSV files still work.

| CSV fields | Meaning per interval |
| --- | --- |
| `window_frames`, `window_fps` | Frames submitted to the window worker and submissions per second |
| `skipped_frames` | Unchanged graphics stamps or identical rendered text frames |
| `frame_bytes` | Total submitted framebuffer bytes (native surface bytes or 4 bytes/pixel RGB) |
| `convert_ms`, `submit_ms` | Total milliseconds preparing frames and queuing them into the window mailbox on the CPU thread |
| `input_samples`, `input_mean_ms`, `input_max_ms` | Count, mean and maximum delay from the earliest forwarded key or mouse event in a burst to the next frame submission |
| `presented_frames`, `dropped_frames` | Frames actually blitted/swapped by the presenter thread and unpresented frames dropped on overwrite |
| `present_ms` | Total milliseconds spent converting, uploading, and blitting on the presenter thread |
| `dirty_rows`, `total_rows`, `dirty_pct` | Submitted dirty rows, total rows, and dirty-row percentage across submitted frames |

The monitor also reports guest traffic without enabling instruction history.
The CSV contains interval totals. The graph divides by interval duration
to show MiB/s and interrupts/s.

| CSV fields | Meaning per interval |
| --- | --- |
| `lfb_fill_bytes`, `lfb_copy_bytes` | Bulk fills and screen-to-screen copies in the linear framebuffer |
| `lfb_upload_bytes`, `lfb_skipped_upload_bytes` | Bulk RAM uploads written and equal uploads skipped, counted separately |
| `lfb_readback_bytes` | Bulk reads from the framebuffer into RAM |
| `ps2_irq12`, `com1_irq4` | Successful PS/2 auxiliary and COM1 interrupt deliveries to the guest |

The byte counts cover completed bulk MOVS and STOS paths only. Scalar
drawing, banked access, self-copies and rejected batches are excluded.
COM1 may carry other serial traffic. One mouse packet can trigger multiple
interrupts. These counters cannot identify when a guest application consumed
an event.

An unchanged text screen still takes conversion time. These timings are
parts of `draw_pct`, not additional time. The window worker may combine
frames before painting. The input delay includes guest idle time, can span
sample intervals and does not establish that the frame responded to input.
It excludes asynchronous paint and monitor refresh. Blank delays mean no
completed input sample. Pauses and resampling discard pending input.


For Windows 95 or another **VGA mode 12h (640×480×16)** guest,
**Diagnostics > Save raw VGA framebuffer BMP (no host cursor)** also writes
`PILdos-frame-PID-TIMESTAMP.bmp` in the current working directory. This is
the guest's exact RGB scanout, without the Windows host pointer or any
host-side mouse overlay. Compare it with a screenshot of the emulator
window: if the cursor is already malformed in the BMP, debug the guest VGA
drawing/plane operations; if it appears only in the window, debug the
host pointer and presentation path. BMP is intentionally opt-in because it
may expose on-screen information (including registration keys).

The regular live snapshot adds `mode12_memory` when VGA12 is active:
the **active** planar controller registers, four per-plane visible-memory
hashes, a 16-colour indexed pixel histogram, and the complete 16-colour
RGB palette. These data make display corruption reproducible even when
the whole-screen RGB hash changes for unrelated reasons. For booted Win95
the `pointer` section can report `com1_stream_active: true` while
`ps2_stream_active: false`; these are distinct drivers, not interchangeable.

Each capture appends one single-line JSON object to
`PILdos-snapshots.jsonl` **in the emulator's current working directory**
(usually the repository root if PILdos.vbs was started there). The record
contains current CS:IP and instruction bytes, CPU registers, step count,
original executable name, best-effort active DOS executable path read
from the current PSP environment, PSP/EXEC nesting, VGA BIOS mode and
sequencer/graphics-controller registers, BIOS keyboard ring pointers, IRQ1
keyboard queue, and host keystrokes awaiting delivery. The initial
executable name may still be COMMAND.COM when it launched a DOS child;
active path lookup is bounded and may report null if guest data is absent.

For installation stalls, compare two snapshots from the same session
taken 30 to 60 seconds apart. The `disk_io` object reports cumulative
`bytes_read` and `bytes_written` for attached fixed disks (`80`, `81`)
and the CD (`E0`). This includes BIOS transfers, ATA sector traffic and
ATAPI disc data. Repeated reads and metadata writes count too. Increasing
counters show device activity, while unchanged counters can also occur
during decompression or other work in memory.

Live snapshots leave dispatch history unchanged. For a short trace, choose
**Diagnostics > Sample next guest slice** with continuous history disabled.
The next scheduled slice (after resume if paused) records up to 256 guest
steps and saves one timestamped snapshot in
`PILdos-sample-TIMESTAMP-PID.jsonl`. The filename uses Unix milliseconds
like the performance CSV. History is restored before writing. A stopped
or waiting guest can produce fewer entries. Sampling adds work during that
interval, so compare normal responsiveness outside it.

For a rolling trace, select **Diagnostics > Enable 256-entry dispatch history**
or set `PIL_DOS_HISTORY` before launch. Take a live snapshot after the
activity of interest. Continuous history bypasses native blocks and can
substantially slow execution. Use **Diagnostics > Disable instruction history**
when finished.

From PowerShell after taking two samples:

```powershell
Get-Content .\PILdos-snapshots.jsonl -Tail 2
```

This is a separate file from `PILdos-stops.jsonl`; an unchanged
stop log does not mean the guest is idle. Snapshots are read-only with
respect to guest CPU, keyboard and VGA state, apart from enabling or
disabling the host-side tracing facility.

While the program has the mouse driver active (it called INT 33h AX=0000h
with `--mouse`), the mouse belongs to the program; hold Shift to select.
With `--host-pointer auto` the Windows arrow disappears over the window
while the driver's cursor is shown (AX=0001h), so the program's arrow is
the only one; a program that hides the driver's cursor and draws its own
needs `--host-pointer hide` for the same effect.

Graphics modes work too: each cell is matched against the glyphs the BIOS
draws it with (the 8x8 font, or the 8x14/8x16 font of modes 10h/12h), so
text the program wrote through the BIOS copies as text. Picture cells and
cells of one colour copy as spaces. In a terminal (`--tty`) the terminal's
own selection does this.

## Termux graphics preview

Build the Rust frontend and start it in a Termux terminal with true-colour Unicode support:

```sh
cargo build --release --locked
./target/release/pil --dos-text
```

When a DOS program changes to a supported graphics mode (CGA 4/5/6, EGA/VGA planar, or VGA 13h), the framebuffer appears as coloured half-block characters fitted to the current terminal dimensions. The final terminal column and row are reserved to avoid wrapping. The renderer does not need Termux:X11 and does not modify guest framebuffer contents. When the program restores text mode the DOS text page is drawn again. Ctrl+] still quits. `DISPLAY`/Termux:X11 by themselves do not open a window; `--window` in a build with `--features x11` does ([X11 window](#linux-and-termuxx11-window)).

For a clearer picture, use Termux's landscape orientation and reduce terminal font size. This is a preview: scaling, aspect ratio, and 24-bit ANSI colour support depend on the host terminal.

## PC speaker

The console plays what the program sends to the speaker: the tone of PIT
channel 2 for as long as port 61h bits 0 and 1 let it through, so `SOUND`,
`PLAY` and `BEEP` in GW-BASIC, game music and benchmark ticks sound at
their own pitch and length. The speaker signal (port 61h bit 1 AND channel
2's output; square wave in mode 3, a one-clock pulse in mode 2, low until
the count runs out in mode 0, high with the gate low) is recorded with the
PIT clock of each change and synthesised at 22,050 Hz about 50 ms behind
the program, averaged over each sample and through a high-pass filter as a
speaker cone moves: a lone switch-on is a click, a square wave a tone. A
sound shorter than 1 ms after at least 10 ms of silence is held for 1 ms,
so ticks that a fast host makes a microsecond long are still heard.

BEL (07h) printed to the console (DOS output, INT 29h, BIOS teletype)
beeps as the IBM AT BIOS does: 896 Hz for 31/64 s; several BELs follow one
another (at most 2 s waiting).

Windows plays the sound through winmm waveOut. Linux and Termux pipe raw
samples to `aplay`, else `pacat` (PulseAudio), whichever is on PATH;
without either nothing sounds. The output opens at the first sound and
closes after a second of silence. `speaker_volume` in pildos.conf (the
setup screen's "Speaker volume") or `--speaker-volume` sets the level
(0 starts no sound at all). The Tk terminal (`--python`) still plays one
click per switch-on.

The Rust console also plays Sound Blaster 2.0 PCM and OPL2 FM audio.
Programs can read DSP status at `22Eh` as a byte or a word. Both reads
acknowledge the DSP interrupt and leave any pending reply at `22Ah`.

## Not done yet

- No drive menu or key log.
- A program's own text-mode font is not used: plane 2 and AX=1100h are
  ignored, and the console draws text modes with Dine's 8x16 font.
  Graphics modes draw what the program's INT 1Fh/43h tables hold.
- The blink attribute bit is not shown as blinking.
- Bytes the program sends to COM1 are dropped.

## A fixed disk for a DOS program

`pil --dos-console PROGRAM --hd-image DISK` attaches the image as fixed disk
80h beside Dine's DOS, for programs that read the disk themselves (benchmarks
that call INT 13h or probe the AT controller). It is not a DOS drive: DOS
keeps its own (`--mount`, `C=`), so the two never write the same file system.
Written sectors go back to the image file. Images of up to 16383 cylinders
(about 7.8 GiB) work; the image is held in memory. INT 13h reports a disk over
1024 cylinders with the usual head translation and reaches all of it through
the extensions (AH=41h, 42h, 43h, 48h). `pil-files --new-hd-image FILE MEGABYTES`
makes an empty image.
