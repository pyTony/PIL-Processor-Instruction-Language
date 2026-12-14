# PIL PC boot handoff · 14 December 2026

**Next checkpoint:** Start Windows 95 normally from a working copy of the installed disk on `dev` with [#442](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/442) merged. Record whether it reaches the desktop, stops again or keeps running without progress. A full desktop boot remains unverified.

## Reproduce

The user reached the hard disk startup menu and **Command prompt only** on the 686 profile. Keep the original image offline as a backup. The disk and shared folder are writable. From the repository root, use a Windows release build of current `dev` and record the commit under test.

```powershell
.\target\release\pil.exe --dos-console --window --config .\win95.conf
```

[win95.conf](../../win95.conf) selects the 686 CPU, unlimited speed, Finnish keyboard, mouse, installation CD and shared DOS programs on D:. Adjust relative paths in a working copy. Comment out the CD and D lines if those resources are absent. For a minimal comparison use the same disk without the profile.

```powershell
.\target\release\pil.exe --dos-console --window --boot-hd .\images\win95-install-ready.img --cpu 686
```

## Evidence and merged changes

- An earlier incomplete Setup image still had the FAT16 INT 18h placeholder. Check a suspect image with `pil --check-hd IMAGE` before changing anything. The later image already reaches the startup menu.
- [#439](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/439) implements PIC special-mask mode. The subsequent 686 boot passed the earlier OCW3 6Bh stop.
- [#440](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/440) added reusable boot profiles. Keep guest-specific preferences in configuration.
- [#441](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/441) adds blank FAT12 floppies. For a startup disk try **Ctrl+Shift+M → Drive A: → New blank floppy** and select 1440 KiB. Booted guests can write to the file. Verify detection and persistence during Setup. Direct Dine DOS image mounts remain read-only.
- The latest supplied stop before #442 occurred at `0028:C0379506` after 77,713,262 steps on IN from secondary DMA status port `00D0h`. Execution continued past the earlier #GP at `0000:D240`. #442 implements register access. Full 16-bit DMA transfers and cascade arbitration remain open.

## Collect the next failure

1. For a stop, compare the newest matching record in `PILdos-stops.jsonl` with the tested build and launch command. Check CPU model, location, instruction bytes, exception history and transitions.
2. For a stall, use **Diagnostics → Save live guest snapshot** twice several seconds apart. Compare execution locations and disk activity. Enable 256-entry dispatch history near the failure if repeatable. Keep the matching performance CSV when investigating throughput.
3. Reproduce the smallest supported hardware operation with an original fixture in [boot tests](../../tests/unit/dos_boot.rs). Check [PC devices](PC_DEVICES.md) and [repository guidance](../../AGENTS.md). Keep device logic in `crates/pil-pc`, firmware in `crates/pil-bios` and UI in `src/host`. Avoid guest-specific instruction skips or hard-coded addresses.
4. Open small PRs against `dev` with tests and updated documentation. Use GitHub CI for validation. Distinguish synthetic test results from live guest observations. Keep private logs, disk images and installation media out of commits.

## Follow-up priorities

- Verify startup disk creation and Windows normal boot before expanding hardware support. Implement further DMA behavior when a trace demonstrates the need.
- Tiny Core reached a shell. Check clipboard selection after releasing mouse capture and use text capture around `dmesg`. Investigate the observed TSC watchdog skew separately from boot failures.
- Termux defaults to terminal rendering. Full VGA and the popup menu require a build with `--features x11`, Termux:X11 and `--window`. See [console controls](../DOS_CONSOLE.md) and [media handling](../DOS_INSTALL_MEDIA.md).
- Defer accelerated PCI graphics until boot is repeatable. A separate 3dfx device alongside VGA/VBE with a host wgpu backend is a design proposal. Evaluate PCI discovery, BAR mapping and framebuffer coherence before selecting a renderer.
