# PIL PC boot handoff · 14 December 2026

> **Archived 27 December 2026.** Replaced by the [later desktop and command prompt evidence](486DX_SVGA_WINDOWS_PLAN.md) and [PC validation plan](../../development/PC_VALIDATION.md).

**Next checkpoint:** Capture the control transfer preceding the VM86 #GP at `0174:10000`. Normal and Safe mode both show the Windows protection error.

## Reproduce

The user reached the hard disk startup menu and **Command prompt only** on the 686 profile. Keep the original image offline as a backup. The disk and shared folder are writable. From the repository root, use a Windows release build of current `dev` and record the commit under test.

```powershell
.\target\release\pil.exe --dos-console --window --config .\win95.conf
```

[win95.conf](../../../win95.conf) selects the 686 CPU, unlimited speed, Finnish keyboard, mouse, installation CD and shared DOS programs on D:. Adjust relative paths in a working copy. Comment out the CD and D lines if those resources are absent. For a minimal comparison use the same disk without the profile.

```powershell
.\target\release\pil.exe --dos-console --window --boot-hd .\images\win95-install-ready.img --cpu 686
```

## Evidence and merged changes

- An earlier incomplete Setup image still had the FAT16 INT 18h placeholder. Check a suspect image with `pil --check-hd IMAGE` before changing anything. The later image already reaches the startup menu.
- [#439](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/439) implements PIC special-mask mode. The subsequent 686 boot passed the earlier OCW3 6Bh stop.
- [#440](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/440) added reusable boot profiles. Keep guest-specific preferences in configuration.
- [#441](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/441) adds blank FAT12 floppies. For a startup disk try **Ctrl+Shift+M → Drive A: → New blank floppy** and select 1440 KiB. Booted guests can write to the file. Verify detection and persistence during Setup. Direct Dine DOS image mounts remain read-only.
- The latest supplied stop before #442 occurred at `0028:C0379506` after 77,713,262 steps on IN from secondary DMA status port `00D0h`. Execution continued past the earlier #GP at `0000:D240`. #442 implements register access. Full 16-bit DMA transfers and cascade arbitration remain open.

## Earlier live stall

The later run added four #GP records and no new terminal stop. The last
`00D0h` stop belongs to an earlier run. The new faults occurred at
`0000:D240`, `020F:006C` (STI in VM86), `F000:F018` (the BIOS INT 08h
entry in VM86) and `FFFE:D240`. The guest continued executing. These
faults alone do not establish why it returned to real mode.

At 311,444,545 steps the 686 snapshot shows `MSW=0012h`, `FLAGS=7046h`
(IF clear), `AX=160Eh` and `0945:0214 EB FD`. This jumps back to
`0945:0213`, one byte before the captured instruction window. All six
performance samples show the jump, with zero disk or CD traffic in the
sampled intervals. Throughput fell from about 13.4 to 6.6 Msteps/s as
native block use fell from 100% to zero, consistent with enabling history
during capture. The loop was present before that change.

## Windows protection error on a subsequent boot

The screen reports “Windows protection error. You need to restart your
computer.” A new 686 capture at 213,438,290 steps shows real-mode
`FF33:432E` in text mode 03h and the same four #GP locations. The dispatch
ring is empty. This is a separate run and does not identify the byte at
`0945:0213` in the earlier run. The fault sequence alone cannot identify
the failing driver or prove an emulator defect.

1. Choose **Logged (BOOTLOG.TXT)** from the Windows 95 startup menu.
   After the failure close PIL and extract the log before another boot
   can rotate it. Use a fresh output name and review it before sharing.
   `pil --dos-read images/win95-install-ready.img BOOTLOG.TXT bootlog-01.txt`
2. Inspect the final initialization entries and any unmatched starts.
   Individual LoadFailed entries can be normal. Compare with Safe mode.
3. For CPU evidence, enable 256-entry dispatch history near the failure.
   The buffer rolls over quickly. A snapshot taken at the prompt may
   only show the error handler. If needed, add bounded tracing of mode
   transitions and exception context in shared code.

## First logged startup

The 96 lines in `bootlog-01.txt` form 48 matched load attempts with 45
successes and three failures. VSHARE succeeded at line 14 before the
later vshare failure at line 74. The first ebios failure at line 72
was followed by successful loads through enable at line 94. The log
ends with a second EBIOS failure at line 96. There are no device
initialization records or unmatched starts. The last line cannot
identify the cause of the protection error.

PIL reports no extended BIOS data area via INT 15h AH=C1h. An EBIOS
probe declining to load is plausible. Verify the actual probe before
changing BIOS behavior. If Safe mode also fails, prioritize tracing the
transition from protected mode to the real-mode error path. If Safe mode
boots, use step-by-step confirmation to narrow down normal startup drivers.
Keep the original disk and the first boot log for comparison.

## Safe mode comparison

The user reproduced the protection error in Safe mode. The only snapshot
from that run was taken at the boot menu at 60,943,536 steps, before the
faults. The older snapshot belongs to a different boot. The Safe mode log
contains 13 distinct #GP sites, including VM86 VGA I/O and HLT at the
BIOS stubs from `F000:F018` to `F000:F027`. VM86 monitors can handle
such traps normally. Check how those stubs are reached, especially where
POST initially points dummy vectors to the IRET two bytes later.

The last new site at 95,323,165 steps is `0174:10000` with VM set,
EFLAGS `23817h` and no instruction bytes. EIP exceeds the usual VM86
code limit by one. The log records a delivered exception, not a terminal
stop. It deduplicates sites and cannot establish the triggering instruction
or whether Windows recovered. Avoid assuming that EIP must be truncated.

Next diagnostic PR: when history is enabled, preserve a bounded tail of
pre-fault dispatches and control transfers at exception delivery, including
CS cache, instruction size and stack context. Attach it to the first
record for each site. Test with synthetic VM86 boundary and return cases.
Compare normal and Safe mode traces before changing execution semantics.
A later snapshot at the error prompt can recover recent exceptions but
the short instruction ring will likely have overwritten the transition.

## Collect the next failure

1. For a stop, compare the newest matching record in `PILdos-stops.jsonl` with the tested build and launch command. Check CPU model, location, instruction bytes, exception history and transitions.
2. For a stall, use **Diagnostics → Save live guest snapshot** twice several seconds apart. Compare execution locations and disk activity. Enable 256-entry dispatch history near the failure if repeatable. Keep the matching performance CSV when investigating throughput.
3. Reproduce the smallest supported hardware operation with an original fixture in [boot tests](../../../tests/unit/dos_boot.rs). Check [PC devices](../../development/PC_DEVICES.md) and [repository guidance](../../../AGENTS.md). Keep device logic in `crates/pil-pc`, firmware in `crates/pil-bios` and UI in `src/host`. Avoid guest-specific instruction skips or hard-coded addresses.
4. Open small PRs against `dev` with tests and updated documentation. Use GitHub CI for validation. Distinguish synthetic test results from live guest observations. Keep private logs, disk images and installation media out of commits.

## Follow-up priorities

- Verify startup disk creation and Windows normal boot before expanding hardware support. Implement further DMA behavior when a trace demonstrates the need.
- Tiny Core reached a shell. Check clipboard selection after releasing mouse capture and use text capture around `dmesg`. Investigate the observed TSC watchdog skew separately from boot failures.
- Termux defaults to terminal rendering. Full VGA and the popup menu require a build with `--features x11`, Termux:X11 and `--window`. See [console controls](../../DOS_CONSOLE.md) and [media handling](../../DOS_INSTALL_MEDIA.md).
- Defer accelerated PCI graphics until boot is repeatable. A separate 3dfx device alongside VGA/VBE with a host wgpu backend is a design proposal. Evaluate PCI discovery, BAR mapping and framebuffer coherence before selecting a renderer.

## Follow-up after #444

The new captured trace identifies the earlier failure: a VM86 far jump from a guest IRQ handler reaches the saved BIOS IRQ0 entry at `F000:F018`. Its private `HLT` faults correctly, but the monitor resumes one byte later, executing the vector tag as an opcode. This repeats across adjacent stubs; after `F000:F02C` a return reaches `0174:F000`, and sequential zero-byte instructions eventually exceed the segment limit. The limit fault itself is not evidence that EIP should wrap.

The executable IRQ0 ROM path now increments the guest BDA tick counter, handles midnight rollover and uses the existing INT 1Ch, EOI and IRET wrapper. The default INT 1Ch entry is executable NOP/NOP/IRET. Real-mode host service dispatch retains the original addresses and behavior. Other synthetic BIOS services remain a separate compatibility concern. A live boot replay is required to see whether Windows progresses beyond this fault chain.
