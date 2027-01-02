# PC devices reference

Hardware device profiles inside the shared PC machine layer (`crates/pil-pc`
and `crates/pil-bios`), independent of any guest program.

## PCI and storage

Configuration mechanism 1 and the PCI BIOS expose the same bus. The
[boot guide](../BOOT.md) lists the functions and ACPI resource windows.
PIIX3 IDE (`8086:7010`) exposes channel timing registers at 40h and 42h
and side timing at 44h. Primary and secondary channels use legacy ports
and IRQ14/15. Dword ATA data I/O is PIO. Bus-master DMA is absent.
See [AC’97 playback](../PCI_AUDIO.md) and [RTL8139 BARs](../RTL8139_TRACE.md)
for driver setup and diagnostics.

## VGA and VESA VBE 2.0 SVGA

- **CRTC & I/O address selection:** Colour-text CRTC registers (`3B4h`/`3D4h`
  index, `3B5h`/`3D5h` data; byte and index/data word accesses) and
  miscellaneous output (`3C2h` write / `3CCh` read, default `67h`) select the
  colour (`3D4h`/`3D5h`, status `3DAh`, BDA `0040:0063` = `3D4h`) or monochrome
  (`3B4h`/`3B5h`, status `3BAh`) bank; inactive bank reads return `FFh`. Cursor
  shape, cursor address, and display start (32 KiB wrap) are writable; locked
  CRTC timing registers `0..7` ignore writes (overflow bit 4 writable), and
  unsupported timing/misc changes stop explicitly.
- **Input Status 0 (`3C2h` read):** distinct from miscellaneous-output
  writes at the same port. The virtual ISA VGA reports a fixed high switch
  sense (bit 4), no pending vertical-retrace IRQ (bit 7 clear), and zero
  reserved bits. The read does not change the attribute controller's
  index/data flip-flop or the selected CRTC bank. Analog monitor sensing and
  vertical-retrace IRQ generation are not modelled; Input Status 1 timing
  and flip-flop behavior at `3BAh`/`3DAh` are unchanged.
- **CGA & Mode 13h:**
  - Modes `04h` (`320x200` 4-colour), `05h` (BW-bit palette variant), and `06h`
    (`640x200` 2-colour) use the CGA interleaved framebuffer at `B800:0000`
    (even lines at `0000h`, odd at `2000h`, 80 bytes/line); `AH=0Bh` and port
    `3D9h` control the CGA palette.
  - Mode `13h` exposes `320x200` linear 8bpp VRAM at `A000:0000` backed by the
    256-entry DAC (`3C6h`–`3C9h`). Both CGA and mode `13h` support `INT 10h`
    pixel read/write (`AH=0Ch`/`0Dh`). Demos: `programs/dos/MANDCGA.COM`,
    `programs/dos/MANDCYC.COM`, `programs/dos/CUBE2.BAS`, `programs/dos/fixtures/mandel13.com.hex`.
- **Graphics-mode text (`graphics_text.rs`):** Modes `04h`/`05h`/`06h`/`13h`
  render 8x8 character cells (`40x25`, or `80x25` in mode `06h`) from the
  original ROM font (`F000:FA6E`, `rom_font.rs`) for `00h`–`7Fh` and `INT 1Fh`
  for `80h`–`FFh` (stops if `INT 1Fh` is 0). Supports `AH=0Eh` teletype (colour
  `BL`; DOS CON uses colour 7 via FreeDOS `INT 29h`), `AH=09h`/`0Ah`, `AH=08h`
  glyph match, and `AH=06h`/`07h` scroll on page 0.
- **EGA/VGA 16-colour planar modes (`crates/pil-cpu/src/vga_planar.rs`):**
  Colour VGA BIOS identity (`AX=1A00h` -> `AL=1Ah`/`BX=0008h`; `AH=12h BL=10h`
  -> `BH=0`/`BL=3` 256 KiB/`CX=0009h`; BDA `0485h=16`, `0487h=60h`,
  `0488h=09h`, `0489h=11h`). Four 64 KiB planes map at `A0000h–AFFFFh` during
  planar modes (`0Dh`, `0Eh`, `10h`, `12h`) and text-mode plane-2 font memory
  (map mask `04h`, read map 2, odd/even and chain-4 off). Ports: `3C4h`/`3C5h`
  sequencer, `3CEh`/`3CFh` graphics controller, `3C0h`/`3C1h` attribute
  controller (flip-flop reset on `3DAh` read). Supports latch loads on reads,
  read modes 0–1, write modes 0–3, data rotate, ALU op, bit mask, map mask,
  `AH=10h` palette/DAC (`00h`–`03h`, `07h`–`09h`, `10h`, `12h`, `15h`,
  `17h`–`19h`), and `AX=1130h` (`BH=0/1/3`; `AX=1101h/1102h/1104h` font loads
  for boot). Verified by `programs/dos/MANDVGA.COM` + `tests/integration/verify_mandel_vga.py`.
- **VESA VBE 2.0 SVGA (`crates/pil-cpu/src/svga_vram.rs`, `crates/pil-bios/src/vbe.rs`):**
  4 MiB SVGA VRAM mapped behind the 64 KiB banked `A0000h` window and the
  Linear Framebuffer at `E0000000h`. `INT 10h AH=4Fh`: `4F00h` (VBE 1.2/2.0
  `"VBE2"` controller info, 64x64 KiB blocks, switchable 8-bit DAC, mode list at
  `C000:4000`), `4F01h` (mode info with `WinFuncPtr` `F000:F323` and
  `PhysBasePtr` `E0000000h` for 4bpp `102h`/`104h`, 8bpp `100h`–`107h`,
  15/16/24bpp `10Dh`–`118h`, 32bpp `120h`–`123h`), `4F02h`/`4F03h` (LFB bit 14,
  no-clear bit 15, legacy `006Ah`), `4F05h` (Window A bank switch + far call),
  `4F06h`/`4F07h` (scanline length and display-start panning), and
  `4F08h`/`4F09h` (6/8-bit DAC width and palette). Host scanout renders all
  4/8/15/16/24/32bpp VBE formats. A booted PC maps the 4 MiB linear
  framebuffer at POST so a driver can test memory before selecting a mode.
  Returning to VGA disables the bank window while retaining this mapping.
  See the [Windows 95 indexed desktop setup](../../programs/win95/README.md).

## PIT channel 0 and joystick absence

- **Channel 0 (`crates/pil-pc/src/pit.rs`):** 1,193,182 Hz input clock, binary
  modes 0 (terminal-count interrupt), 2 (rate generator), 3 (square wave,
  aliases 6/7 for modes 2/3) and 4 (software-triggered strobe), with low-only,
  high-only, or low/high byte access. Count 0 means 65,536, and count 1 is
  invalid only in modes 2/3. Mode 4 loads a complete count on the next PIT
  clock, counts down and produces a single rising IRQ0 edge one clock after
  terminal count; the count continues wrapping without periodic IRQs. A
  partial low/high rewrite in mode 4 does not stop counting, and a complete
  rewrite retriggers the strobe. Counter latches hold an unread snapshot;
  a new control word holds the previous count/IRQ total until reload completes.
  Mode 2/3 live reloads preserve the phase for an unchanged divisor.
  Modes 1/5, BCD, channel 1, status read-back, and GATE transitions remain
  unsupported. Read-back count latches for channels 0 and 2 are supported.
- **Clocks & timer hooks:** Host-clock sessions advance PIT phase and BIOS
  ticks from monotonic host time (clockless sessions advance whole BIOS ticks
  deterministically). Custom real-mode `INT 1Ch` hooks run through a synthetic
  BIOS IRQ0 wrapper (saving `EAX`/`DS`), and guest real-mode `INT 08h`
  handlers receive IRQ0 through the PIC.
- **Absent game port:** Port `201h` reads `FFh` and ignores writes; `INT 15h
  AH=84h` returns unsupported (`AH=86h`, `CF=1`).

## 8259A special-mask mode

Both controllers accept OCW3 at their command ports (`20h` and `A0h`).
`68h` enables special-mask mode and `48h` restores normal priority rules.
`6Bh` also selects the in-service register (ISR) for command-port reads.
`0Ah` and `0Bh` switch between request and service reads without changing
the mode. ICW1 resets it separately on each controller.

In special-mask mode, a masked in-service line no longer blocks lower
priorities. Its ISR bit stays visible until cleared. A nonspecific EOI
skips masked service bits, while a specific EOI can still clear one.
Slave interrupts must also pass the master cascade priority check.
Polling and priority rotation remain unsupported.

## Primary DMA controller

Windows 95 Setup reported a word read at port `0Ah`. The primary 8237
uses two adjacent byte ports for a word transfer. The single-channel
mask (`0Ah`) and mode (`0Bh`) are write-only, so both reads float high
and a scalar word read returns `AX=FFFFh`. Reading them leaves the mask intact.

The recorded stop at `03AF:598D` was an unprefixed `INSW` (`6Dh`) with
`DX=000Ah` and `CX=0`. It writes one word to `ES:DI`, preserves `EAX` and
advances `DI` by two with the direction flag clear. The bytes at the
instruction pointer also spell `meMSMOUSE.INF`. This suggests a possible
control flow or memory problem. The stop alone cannot establish how the
guest arrived there. For a repeat stop, enable **Diagnostics > Enable
256-entry dispatch history** shortly before the failure and check
`recent_dispatches` in the last record of `PILdos-stops.jsonl`.

Word transfers must fit within `00h` through `0Fh`. Each byte uses the
same channel and register logic as a byte instruction, low port first.
To read both halves of a channel address or count, issue two byte reads
at the same port. A word starting at `0Fh` and doubleword accesses still
stop before changing controller state.

## Secondary DMA controller

Windows 95 hard-disk startup stopped at `0028:C0379506` while reading
`00D0h`, the status register of the AT secondary 8237. The idle controller
returns zero. Bits 4–7 reflect software requests until cleared. Reading
status leaves requests and masks intact.

The controller uses even ports from `C0h` through `DEh`. Address and count
registers share a low/high byte pointer independent of the primary DMA
controller. A word at an even port reads the register once with the high
byte floating high. Master clear resets requests, masks all channels and
resets the byte pointer. Channel 5 (`C4h`/`C6h`/`8Bh`) supports 16-bit
memory-to-device DMA transfers with terminal-count reporting in status bit 1
(`D0h`) for Sound Blaster 16; channels 4, 6 and 7 remain register-only without
cascade arbitration.

## Serial port detection

The standard UART bases for COM1 through COM4 are `3F8h`, `2F8h`, `3E8h`
and `2E8h`. Dine splits a word access into two byte accesses in increasing
port order. Both must fit in the same eight-register UART. A word starting
at offset 7 stops before touching the scratch register.

Windows 95 OSR2 Setup stopped at `1A57:DE1F` on `IN AX,DX` with `DX=02EEh`.
COM4 is absent, so the modem status and scratch registers both read as
`FFh`, giving `AX=FFFFh`. On an attached COM1, the equivalent read at
`03FEh` returns the live modem status in `AL` and the scratch byte in `AH`.

## Sound Blaster 16 digital audio and CT1745 mixer

- **Configuration (`crates/pil-pc/src/soundblaster.rs`):** Emulates a **Sound
  Blaster 16** (`DSP 4.05`, `CT1745` mixer, `BLASTER=A220 I5 D1 H5 T6`,
  inherited by EXEC children) with 8-bit DMA channel 1 (`83h`), 16-bit DMA
  channel 5 (`C4h`/`C6h`/`8Bh`), and OPL2 FM synthesis at `388h`/`389h` and
  Sound Blaster aliases `220h`/`221h` and `228h`/`229h` (`222h`/`223h` report
  idle status without OPL3 extended voices). OPL3 extended synthesis, MIDI
  input/UART (`30h`–`37h`), recording/ADC DMA (`B8h`–`BEh`, `C8h`–`CEh`), and
  hardware ASP/CSP microcode remain unsupported.
- **Ports & DMA:** Reset via `226h` (`1` then `0` -> `AAh` at `22Ah`), write
  status at `22Ch`, 8-bit read status/IRQ ack at `22Eh`, 16-bit IRQ ack at
  `22Fh`, DSP version `4.05` (`E1h`), and copyright string (`E3h`:
  `COPYRIGHT (C) CREATIVE TECHNOLOGY LTD, 1992.\0`). Supports legacy 8-bit
  commands (`10h`, `14h`, `1Ch`, `20h`, `38h` MIDI Write Poll consuming 1 data
  byte with no reply or IRQ while external MIDI OUT is unconnected, `40h`, `48h`,
  `80h`, `90h`, `91h`, `D0h`/`D1h`/`D3h`/`D4h`/`D8h`/`DAh`,
  `E0h`/`E1h`/`E4h`/`E8h`, `F2h`), SB16 playback and rate commands (`41h`, `42h`,
  `45h`, `47h`, `B0h`–`B6h` 16-bit signed/unsigned mono/stereo DMA, `C0h`–`C6h`
  8-bit signed/unsigned mono/stereo DMA, `D5h`/`D6h`/`D9h` 16-bit
  pause/resume/exit-auto, `F3h` 16-bit software IRQ), and no-ASP probe
  commands (`03h` idle status `00h`, `04h`/`05h`/`0Eh` ignored after
  consuming their parameters, `08h 03h` absent chip version `FFh`, and
  `0Fh` returning `00h`). The optional ASP/CSP itself is not emulated.
  Status behavior follows 86Box; absent-chip version follows DOSBox-X. Channel 1 wraps within
  64 KiB and channel 5 wraps within 128 KiB (ignoring `8Bh` bit 0), reading
  physical RAM at bounded `4,000`–`44,100 Hz` rates. Stereo playback is
  downmixed to mono for the host audio player.
- **CT1745 Mixer (`224h`/`225h`):** Supports mixer reset (`00h`), SB16 stereo
  volume/switch/gain/tone registers (`30h`–`47h`), SB Pro compatibility
  aliases (`04h`, `0Ah`, `0Ch`, `0Eh`, `22h`, `26h`, `28h`, `2Eh`), IRQ setup
  `80h` (`02h` = IRQ5, `04h` = IRQ7), DMA setup `81h` (`22h` = DMA1+5, `02h` =
  DMA1 only), and read-only interrupt status `82h` (`20h` | bit 0 for 8-bit IRQ
  | bit 1 for 16-bit IRQ). Master, Voice, and MIDI volumes scale PCM and OPL2
  samples sent to host audio.
- **Board identification** on the emulated DSP `4.05` leaves the reply queue
  and interrupt state unchanged for the ESS AudioDrive (`E7h`) and Jazz16
  board revision (`FAh`) probes. Windows 95 OSR2 Setup wrote `FAh` to `22Ch`
  at `1A57:DE30`. In command position this byte takes no arguments, so a
  following `E1h` still returns version `4.05`. When a command is waiting
  for an argument, `FAh` is ordinary data.
- **DSP status word reads** use two ISA byte accesses. `IN AX,DX` at `22Eh`
  puts the reply-ready bit in `AL` and the `22Fh` 16-bit acknowledgement value
  in `AH`. Lower status bits read `2Ah` (`AAh` when a reply is waiting, `2Ah`
  otherwise). Reading `22Eh` acknowledges the 8-bit DSP interrupt (`82h` bit 0),
  reading `22Fh` acknowledges the 16-bit DSP interrupt (`82h` bit 1), and
  reading `22Eh` leaves replies available at `22Ah`. Both status ports ignore
  writes. The boot sector regression covers the word probe that stopped Windows
  95 OSR2 Setup at `1A47:DE1F`.
- **Host output:** Queues up to 8 PCM blocks to Rust host audio (`--dos-console`
  / `--pildos`; muted with `speaker_volume=0`). Note: `tools/dos_terminal.py`
  exercises guest DMA/IRQ logic without forwarding PCM audio to the host.

### Virtual-8086 disk BIOS chains

The virtual-machine monitor may explicitly chain to the original INT 13h
ROM address after intercepting the software interrupt. The disk firmware
callback recognizes that entry in V86 only when the instruction bytes
match and the mapping is either the original ROM or a genuine 4 KiB shadow
copy of its page at the same page offset (accepting per-VM shadow pages
with other vectors or bytes patched while rejecting unrelated guest pages or
modified entry bytes). A private marker alone is insufficient. It uses the active guest address space for
BDA, sector buffer and saved FLAGS access, and returns CF in the interrupt
frame before the ordinary CPU IRET. It does not intercept the guest's INT
13h, alter the IDT, or grant port access. The disk service retains the
existing host-backed firmware abstraction: it does not emulate intermediate
ATA/FDC I/O traps, and memory-access errors during the host service are
reported as service stops. A modified guest replacement page is not
intercepted. Opt-in exception history also records the physical instruction
address and paging state to distinguish a ROM shadow from the original.

### VGA feature control readback

Windows 95 reached 32-bit protected-mode display initialization and stopped
on IN AL,DX (DX=03CAh) at 0028:C0273219. The VGA feature control register
reads at 03CAh and writes at 03DAh (color) or 03BAh (mono), selected by the
miscellaneous output register. Retain bit 3 (vertical sync select), with
reserved bits zero, and reset to zero on device reset. This is register
readback only: there is no external monitor sync pin or feature connector.
Input Status 1 reads keep their existing retrace and attribute flip-flop
behavior. See VGADOC3, VGA.TXT, ports 3CAh and 3DAh.

### Virtual-8086 video BIOS chains

The INT 10h ROM callback uses the same firmware identity and 16-bit frame
validation as INT 13h. Existing video BIOS services run in the current
guest address space, with the original IRET and status flag convention.
Unsupported video services still stop explicitly. In particular, a monitor
can use PUSHF / CALL FAR to set a standard planar graphics mode and query
it without executing the private HLT marker. A replacement page with only
the callback signature is not recognized. This host-assisted implementation
does not generate every intermediate VGA port transaction or reflect memory
access errors as guest page faults.

### Virtual-8086 keyboard BIOS chains

INT 16h uses the shared firmware identity and interrupt-frame checks.
AH=01h/11h return keyboard availability in the saved ZF and do not consume
a queued key. Other supported nonblocking services retain caller flags.
Reads with a queued key use the existing BIOS ring; an empty blocking
read stops explicitly pending guest IRQ/wait integration. No privilege
checks for IRET or ordinary guest instructions are bypassed.

### Virtual-8086 equipment and conventional-memory queries

The validated INT 11h/12h firmware callbacks return the current guest BIOS
data area words at 0040:0010 and 0040:0013, preserving caller FLAGS.
Booted real-mode queries use the same BDA values; the standalone DOS
profile retains its previous defaults. Guest paging is respected.

With dispatch history enabled, live snapshots also include `short_loops`:
up to eight distinct observed one- or two-dispatch loops with up to 64
recent dispatches captured on initial detection (eight repeated states).
This retains the approach before ordinary history is overwritten by a
busy wait. It is a diagnostic hint only: it neither stops the guest nor
proves a deadlock, and does not change CPU or interrupt behavior.

### Byte-addressed unchained VGA scanout and system probe

Register-programmed 256-colour unchained modes now render from the four
planes using the live CRTC horizontal/vertical geometry, byte-addressed
start, and twice the Offset register for per-plane row stride. The BIOS
mode identifier remains FFh for register layouts without a BIOS mode.
Scanout follows the CRTC and attribute registers even when the CPU host
aperture is remapped away from A0000h (for example to B8000h while BIOS
text writes continue in the background), and BIOS cursor/teletype calls
preserve CRTC Start Address unless the display page or mode changes. When
vertical scan doubling is off (`repeat == 1`, such as 320x400), pixels
are doubled horizontally (`640x400`) to preserve the VGA aspect ratio.
The renderer reads planes directly, including zero-valued pixels and 64 KiB
address wrap, without modifying latches. Other CRTC addressing modes,
split-screen line compare and panning are not implemented here.
Reference: FreeVGA CRTC register descriptions (13h, 14h and 17h).

The validated INT 15h AH=F9h VM86 callback reports the already implemented
unsupported BIOS service result (AH=86h, CF=1). Other INT 15h subfunctions
are unchanged. Live snapshots now include CRTC registers, classified display
mode, both PICs' base/IMR/IRR/ISR, PIT clock/edge sample, BIOS ticks and recent
control transitions. These diagnostics distinguish a hidden framebuffer
from a guest wait with a masked or in-service interrupt.

### VM86 text mode changes with paged video memory

A standard INT 10h AH=00h text mode change preflights its complete BDA and
video write plan before committing. A non-present or protected page raises
an architectural #PF through the guest IDT, with the original ROM entry as
the retry address, rather than a fatal host service error. The monitor can
resolve the fault and return to the callback. Paging permissions, other
BIOS faults and the normal IRET checks are unchanged. This covers standard
text mode sets only; additional restartable firmware operations need their
own typed fault paths and tests.

### VM86 RTC calendar/time BIOS chains

INT 1Ah AH=02h–05h may chain to the original ROM in a booted VM86 guest.
The existing RTC service reads or sets the session-local clock and publishes
CF through the validated caller frame before the CPU executes IRET. It does
not change host time or the PIT/BDA tick counter. The BIOS tick services and
other INT 1Ah functions are not added to the VM86 callback here; existing
BCD validation and daylight-saving flag limitations remain unchanged.

### Legacy CGA mode-control writes during VGA mode transitions

The booted VGA register profile accepts port 3D8h writes without changing
VGA geometry, palette or the CGA shadow when its register-derived display
is text, planar, VBE or temporarily unclassified. Standard VGA mode
selection is performed by its indexed registers, not the legacy CGA latch.
The explicit CGA graphics profile and direct-DOS CGA compatibility rules
remain bounded as before. This removes a fatal mode-control rejection;
it does not implement a new display driver or establish monochrome scanout
accuracy. QEMU's standard VGA port registration is a useful independent
reference for the distinction between VGA and legacy CGA ports.

### Scanout band diagnostics

Live snapshots include nonblack RGB pixel counts in consecutive 16-row
bands. Register-derived unchained 256-colour modes additionally include
indexed-data counts and hashes over the same visible address sequence,
latched CRTC start, geometry and stride. Their full backing-plane and DAC
summaries are included even if the BIOS mode byte does not say 13h.
Attribute registers are captured alongside CRTC, sequencer and GC. These
read-only diagnostics distinguish a changing framebuffer from palette or
address changes, but do not implement new VGA scanout behavior.

### BIOS 8x8 ROM font reload

INT 10h AX=1112h loads the same ROM font into the requested plane-2 font
block as AX=1102h, but also reprograms the modeled 400-line text profile
to 50 rows (8 scanlines per character), updates BIOS character height,
row count, page length and cursor, and preserves text cells. AX=1114h
restores the existing 25-row 8x16 profile through the shared height helper.
The ordinary real-mode and validated VM86 video BIOS paths both use this
implementation. Nonstandard text timings, full multi-page 50-row BIOS
console operations and additional font-service page fault reflection remain
outside this change. Reference: RBIL INT 10h AX=1112h and AX=1110h.

### VBE service tracing through VM86

Opt-in BIOS service tracing (`PIL_SERVICE_TRACE=1`) now records completed
INT 10h calls through the validated VM86 ROM callback as well as real-mode
services. The bounded `vbe_calls` snapshot ring retains the last 256 VBE
requests (AX/BX/CX/DX, DS/ES and returned AX/status), independently of DOS
and keyboard polls. VBE mode-set calls also appear in `video_mode_calls`.
The VM86 location is the original ROM entry, not the guest caller. A rejected
callback or a fault before completion is not a successful service record.
This does not change VBE capabilities or driver behavior.

### VM86 optional system configuration query

INT 15h AH=C0h now follows the existing real-mode unsupported-result
contract (AH=86h, CF=1) when a virtual-8086 monitor chains to the validated
original BIOS entry. The callback preserves the other registers and saved
flags, then returns through IRET. It does not advertise a new BIOS system
configuration table or change the machine's hardware profile. Other INT
15h VM86 functions remain outside this change.

### Executable ROM INT 09h, INT 15h AH=4Fh/90h/91h, and patched ROM shadows

- **Executable BIOS IRQ1 (`INT 09h`, `F000:F01B`):** Jumps to real 16-bit
  8086 ROM code (`crates/pil-bios/src/int09_rom.rs`) that reads port `60h`,
  invokes `INT 15h AH=4Fh`, updates BDA shift/lock/enhanced state
  (`0040:0017`, `0018`, `0096`), translates scan codes into the BDA ring
  (`0040:0080..0082`, initialized to `001Eh..003Eh`), handles Ctrl+Break
  (`0040:0071` bit 7, `INT 1Bh` as `NOP; NOP; IRET`), and sends EOI to port
  `20h`. Real-mode Dine programs retain host-assisted `INT 09h`, while
  reflected VM86 IRQ1 executes real instructions so VMM port traps apply
  normally.
- **VM86 BIOS shadow & service updates:** `vm86_callback_frame` accepts a
  4 KiB ROM shadow page at matching page offset when its 256-entry table
  overwhelmingly matches the original ROM and the target entry's
  `[F4, n, CF]` bytes remain intact. `vm86_system_probe_entry` handles
  `INT 15h AH=4Fh`, `90h`, and `91h`, and `INT 10h AH=12h BL=30h AL=02h`
  returns `AL=12h` (400-scanline text resolution selected).

### Traced protected-mode page faults

Taking a live snapshot enables dispatch history, as before. While history
is enabled, delivered #PF records include a `page_fault` object with the
pending CR2, CR3, error code, PDE/PTE (null for unavailable entries), CPL,
VM86 flag and pre-delivery dispatch/transition context. Page-table values
are sampled without a new page walk, A/D changes or TLB fill and describe
the table contents, not necessarily a cached translation. The desktop
stop log records at most 128 distinct traced #PF instruction sites between
snapshots, with recent distinct sites also visible in subsequent snapshots.
Untraced demand paging keeps the old logging behavior. Take a snapshot
before reproducing a Windows fault to enable this capture and reset the
logging window.

### VGA register write tracing

A live snapshot also starts a bounded `vga_register_trace` for subsequent
guest OUT instructions. It records actual changes in sequencer, graphics
controller, attribute and CRTC registers and the monochrome/color bank
select, with CS:EIP, VM86, CR3, port, access width, value and BIOS mode-set
counter. Index selection alone, unchanged values, DAC palette data and
host-assisted BIOS writes are not recorded; use the existing service trace
for BIOS calls. The first 256 and latest 1024 changed accesses are retained.
The trace is passive and disabled by default; disabling live trace clears it.
Take a desktop snapshot before opening MS-DOS Prompt and another after the
failure, before interacting with the black screen.

### VGA BIOS parameter tables

POST publishes the VGA video save-pointer chain at BDA 0040:00A8. The
read-only ROM table at C000:5100 uses the standard 29-entry, 64-byte
layout and contains the existing modeled 400-line text modes and
planar/256-color register profiles. Unsupported alternate scan-line and
legacy CGA/EGA profiles have zero entries and are not newly implemented.
A secondary table describes the single color VGA display. Warm POST
restores the BDA pointer; guest mode changes do not replace it.
References: RBIL MEMORY.LST (0040:00A8), HelpPC Video Information Tables
(https://stanislavs.org/helppc/video_information.html).

### Executable ROM INT 10h, INT 16h blocking wait, and full VGA parameter table

- **Complete VGA parameter table & scanline selection (`crates/pil-bios/src/video_parameters.rs`, `planar.rs`):**
  The read-only parameter table at `C000:5100` populates standard VGA entries
  `00h..=07h` (200/350/400-line text and CGA modes `00h..=07h` plus `00h*`/`01h*`/`02h*`/`03h*`/`07h*`)
  and `0Dh..=1Ch` (`0Dh`–`13h` plus alternate 400-line/9-dot entries), leaving
  EGA/mono-specific `08h..=0Ch` zeroed. `INT 10h AH=12h BL=30h` supports
  `AL=00h` (200 scanlines), `AL=01h` (350 scanlines), and `AL=02h` (400
  scanlines), updating BDA `0040:0089h` and returning `AL=12h`.
- **Executable ROM `INT 10h` (`crates/pil-bios/src/int10_rom.rs`):**
  The `INT 10h` vector executes 16-bit ROM code at `F000:D000` for `AH=00h`
  (mode set via real byte `OUT`s to VGA registers, Plane 2 font loads, palette/DAC
  writes, and BDA/VRAM clear), `AH=01h` (cursor shape via `3D4h`/`3D5h` + BDA),
  `AH=02h` (cursor position via `3D4h`/`3D5h` + BDA), `AH=05h` (active page
  start address via `3D4h`/`3D5h` + BDA), and `AH=0Eh` (text-mode teletype
  output, line wrap, bottom-row scroll, BDA cursor update, and CRTC `0Eh`/`0Fh`
  cursor `OUT`s), preserving caller flags across `AH` dispatch (`PUSHF`/`POPF`)
  and forwarding graphics modes, BEL (`07h`), TAB (`09h`), invalid BDA geometry,
  and remaining subfunctions to `VIDEO_CALLBACK_OFFSET`.
- **VM86 video `#PF` reflection (`crates/pil-bios/src/console.rs`, `services.rs`):**
  Before executing host-assisted VM86 text-mode `INT 10h` (`AH=06h..0Ah`,
  `13h`, and forwarded `0Eh` cases), `preflight_vm86_video` checks the target
  linear VRAM window and caller buffer for guest paging faults so demand-mapped
  pages reflect `#PF` cleanly and retry after mapping, while ROM text-mode
  `AH=0Eh` faults naturally in guest instructions.
- **VBE preservation under VM86 port trapping (`crates/pil-pc/src/vga_regs.rs`):**
  Untrapped VGA register writes triggering sequencer reset (`seq[0] & 3 != 3`)
  or alphanumeric text selection (`gc[6] & 1 == 0`) clear active VBE (`svga`
  aperture and VBE state) in `vga_regs::sync`, whereas VM86 `OUT` traps during
  `INT 10h AH=00h` intercept before reaching host VGA hardware so an active
  host VBE framebuffer stays intact for windowed sessions.
- **Executable ROM `INT 16h` (`crates/pil-bios/src/vectors.rs`):**
  `INT 16h` enters 16-bit ROM code (`INT16_GUEST_OFFSET`) where blocking reads
  (`AH=00h`/`10h`) poll the BDA keyboard ring (`0040:001Ah` vs `0040:001Ch`) with
  `STI; HLT` until a key arrives (preserving flags with `PUSHF`/`POPF`) before
  forwarding to `KEYBOARD_BIOS_CALLBACK_OFFSET`.

## RTC alarm registers

CheckIt stopped on a write of `11h` to CMOS register `01h`. Ports
`70h/71h` now expose independent alarm seconds, minutes and hours at
`01h`, `03h` and `05h`. All three start at zero and retain raw bytes,
including wildcard bits, across calendar SET changes. Writes affect only
the emulated RTC. Status B AIE enables matching. Status C AF records
a match. See [RTC integration](RTC_INTEGRATION.md) for IRQ8 and BIOS calls.

## Optional floppy tape register

Windows 95 stopped on a byte read at `03F3h` during hardware probing.
The booted PC reports a legacy µPD765A through VERSION. Its optional
tape drive register is absent. Byte reads return `FFh` and writes are
ignored, preserving the selected drive and pending commands. This port
is separate from the secondary IDE channel at `170h` and `376h`.

## Real-mode single stepping

CheckIt stopped on HLT with TF set and IF clear. The DOS execution loop
samples TF before an instruction and delivers INT 1 after successful
execution of ordinary CPU instructions, including HLT. The saved IP
points past HLT. The handler starts with TF and IF cleared and DR6.BS set.
With TF and IF both clear, HLT retains the monitor stop. This change
covers real mode only. Protected-mode debugging, VM86 debugging and
hardware breakpoints are separate work.

## Investigating compatibility-mode disk access

When a virtual-8086 monitor chains to INT 13h for a fixed disk CHS
read, write or verify or an extended read or write, the BIOS ROM programs ports 1F2h through 1F6h
and reads status at 1F7h. These guest instructions let the monitor
trap I/O and compare the selected drive and sector with the BIOS request.
The BIOS callback still performs the transfer once. The setup itself
issues no ATA command and generates no IRQ14. The ROM uses native CHS
when the geometries match and LBA28 for translated geometry, a different
programmed geometry or an EDD packet. The direct BIOS path remains for
busy or data-requesting devices, requests outside the LBA28 range,
extended transfers over 256 sectors and snapshots without the LBA stub.

On a Windows 95 installation, bypassing port I/O produced
`ESDI trap handler not called` in IOS.LOG. Selecting only the drive
produced `ESDI sector mismatch`. With the CHS registers populated,
a boot with two fixed disks and a secondary CD showed IDENTIFY and
READ SECTORS on both primary units and only units 00 and 01 listed
as using real-mode drivers.

Compare live snapshots after startup and after reading an uncached file.
`devices.ata.units` lists primary master then slave. Counters track direct
ATA commands issued, including failed attempts. BIOS sector calls also
contribute to `disk_io` without issuing ATA commands. Increasing disk bytes
with unchanged ATA command counts is consistent with BIOS access.
`last_failure` stores decimal command and error bytes across software resets.
A rejected IDENTIFY PACKET (161) on a fixed disk can be normal probing.

For a Windows 95 Code 10 report, record the affected controller's port
range and IRQ. Compare C: alone with C: plus the shared D: disk on separate
working copies, keeping the secondary CD attached. Check IOS.LOG and the
Performance tab before attributing the fallback to a particular command.

## ISA NE2000 library model

The `pil_pc::ne2000::Ne2000` device models a DP8390 register interface,
16 KiB of packet memory, remote DMA, an IRQ latch and Ethernet frames.
Construct it with `Ne2000::new(false)` for offline tests. The virtual NAT
gateway answers ARP even with host networking disabled. Only opt into
host I/O when the caller has explicitly enabled networking.

The caller supplies offsets relative to the board base (default 0x300)
and widths in bytes to `read` and `write`. Call `tick` to poll for replies,
check `irq_pending` and call `mark_irq_signalled` after delivery. Run
`cargo test --locked -p pil-pc --lib ne2000` for examples.

This is a standalone device model. The console still uses the PCI RTL8139
for `--net`. ISA bus registration, PIC routing and snapshot support for
this adapter remain separate work.

### IDE IRQ acknowledgements and RTL8139 timer

POST and reset install a real INT 76h disk handler (BDA disk-interrupt flag
and EOI to both PICs) and an INT 77h EOI handler. Guest drivers can replace
these vectors as before. In normal fully nested mode, an unacknowledged
slave interrupt blocks further slave interrupts at the master cascade.
A regression fixture queues IRQ11, IRQ14 and IRQ15 together; another checks
that pending slave requests drain in priority order after both EOIs.

The RTL8139 TCTR register is a wrapping 32-bit counter driven by nominal
33 MHz host-monotonic time. Writes restart it at zero, and reads sample it
once per port or MMIO access. Saved states retain the sampled count and
resume from it. TimerInt comparison/timeout IRQs are still unmodelled.

FreeDOS extended-memory copy faults require the hidden DS/ES limits, not
just the visible selectors. Non-page exception records now record the six
segment caches (ES, CS, SS, DS, FS, GS) even without instruction history.
The real-mode limits are not relaxed.
