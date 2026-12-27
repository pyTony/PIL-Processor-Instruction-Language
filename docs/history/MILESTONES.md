# Earlier development milestones

[Recent changes](../../RECENT.md) · [Documentation](../README.md)

## Windows 95 OSR2 MS-DOS Prompt (18 December 2026)

The [platform plan](../development/486DX_SVGA_WINDOWS_PLAN.md) records the
windowed command prompt test. See [PC devices](../development/PC_DEVICES.md)
for the BIOS interrupt and VGA implementation.

## Windows 95 OSR2 milestone (15 December 2026)

User-verified on the local Windows host: Windows 95 OSR2 installation completed,
Normal Mode reached the desktop with instruction history disabled, Calculator
returned 2 for 1+1, Notepad accepted typing, and shutdown reached the
safe-to-turn-off screen. These are manual observations, not automated CI
coverage or a general Windows compatibility guarantee.

Known limitations: VGA cursor trails and bitmap corruption, defective boot-logo
display, and warm restart and file persistence not yet verified. The full
486DX platform milestone remains open. This is an alpha development milestone,
not a published runtime release. Proprietary installation media, disk images
and private diagnostic logs are not included.

## Historical development increments

The entries below record earlier milestones, not the current project status.

### 0.34.0-alpha.1

AH02 character capture, AX3700 switch query and real-mode LES are implemented;
Windows/Linux CI40624671136 passed328 tests and199 backend cases. Reports now identify version and step budget.
See [development log](../development/STATUS.md) and the
[feature matrix](archive/delivery_source/FEATURE_MATRIX.md) for contracts and limits.

## Previous delivery: 0.33.0-alpha.1

[PR38](https://github.com/pyTony/PIL-Processor-Instruction-Language/pull/38) adds DOS AH25/35 vector
services and ordinary-RAM memory XCHG86/87, including explicit memory LOCK.
[Windows/Linux CI40621030314](https://github.com/pyTony/PIL-Processor-Instruction-Language/actions/runs/40621030314)
passed319 Rust tests,185 full-state cases (7,224,306 trace bytes), standalone
build/package checks and full Mandelbrot comparisons. No new full FreeDOS-image,
ARM or legacy hardware run is claimed. Details: [development log](../development/STATUS.md),
[DOS service contracts](../DOS_PROBE.md), [feature matrix](archive/delivery_source/FEATURE_MATRIX.md).
