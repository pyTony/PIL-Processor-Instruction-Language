# Booted PC validation plan

This replaces the [Linux boot plan](../history/plans/LINUX_BOOT_PLAN.md),
[486DX and Windows roadmap](../history/plans/486DX_SVGA_WINDOWS_PLAN.md)
and [December boot handoff](../history/plans/PC_BOOT_HANDOFF.md).
For direct ELF or PE execution use the [cross-OS plan](CROSS_OS_NATIVE_TARGETS_PLAN.md).

## Reference baseline recorded on 27 December 2026

The shared [machine and firmware](DINE_ARCHITECTURE.md) boot disk and CD
images. Protected-mode execution uses [guarded blocks](BLOCK_COMPILER.md).
The 386 remains the default. The 486DX profile includes the 486 instructions
and alignment checks. The proposed 486 CPUID extension changed direction.
[The decoder](../../crates/pil-cpu/src/guest.rs) enables CPUID on 586 and
686. The 686 profile includes MMX with an FPU, conditional moves and x87
FCMOVcc, FCOMI, FUCOMI and their popping compare forms.

Configurable RAM and E820, secondary IDE ATAPI, 8042 AUX input, RTC IRQ8,
PCI and ACPI tables are implemented. The display has a 4 MiB VBE 2.0
framebuffer with banked and linear access. The old 1–2 MiB proposal and
Tseng chipset target do not describe the current adapter.

## Checks to run

Record the commit, guest build, CPU, RAM, media, display driver and exact
[boot command](../BOOT.md). Use a disposable disk copy for persistence tests.

1. **Tiny Core Linux.** The previous run reached a shell with 256 MiB.
   Capture fresh kernel messages for TSC calibration, FXSR and ACPI. Check
   that PCI0 resources cover both IDE channels and the assigned BARs.
   Compare disk and CD discovery with networking off and on. With `--net`,
   check [RTL8139 driver binding](../RTL8139_TRACE.md) and record which BAR
   the driver uses.
2. **Linux graphics.** Run `Xvesa -listmodes` and check for 1024×768 at
   32 bpp. Run `startx` separately and check the displayed image and input.
   A successful mode query alone establishes only BIOS enumeration.
3. **Windows 95 OSR2.** Earlier manual runs reached the desktop and a
   windowed command prompt. Repeat the [driver and scanout checks](GRAPHICS_COMPATIBILITY.md),
   including pointer trails and bitmap corruption. Save a file, restart
   without copy-on-write, and verify its contents after a warm restart
   and a fresh boot. Record shutdown and restart separately. Installation,
   the desktop and a windowed MS-DOS Prompt were previously demonstrated;
   [#617](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/617) reports a subsequent headless
   HDD boot using the original DINE display driver. For a persistence check
   use a disposable writable HDD copy; verify the exact saved file contents,
   not merely a successful boot or snapshot restore. Separately test persistent
   COW if needed; a volatile COW run cannot establish base-image persistence.
4. **ReactOS.** [#564](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/564) reports a successful
   installed ReactOS 0.4.16 COW HDD desktop boot and verified mouse movement
   after correcting COM1 IRQ4 starvation. Do not conflate this with a LiveCD
   run. For [#510](https://github.com/pyTony/PIL-Processor-Instruction-Language/issues/510), record the exact
   LiveCD revision and current dev SHA, and verify desktop keyboard/mouse,
   redraw, command prompt and CD-ROM file access.

Keep guest media and private logs outside Git. Reduce failures to original
fixtures in the shared CPU, BIOS or device layer.

## Shared storage validation

See the [hybrid OS plan](HYBRID_OS_PLAN.md). Test folder-disk host change warnings,
conflict recovery and refresh after guest shutdown separately from future live
sharing. Never edit the raw FAT image from the host while the guest has it mounted.
