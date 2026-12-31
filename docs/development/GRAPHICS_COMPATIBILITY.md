# Shared DOS / Windows 95 graphics compatibility

## Scope and evidence

An earlier Windows 95 test stopped on IN from 03D1h during driver changes.
Standard 16-colour VGA and several high/true-colour modes were demonstrated;
some higher-resolution and alternate driver probes failed. Treat these
as historical observations, not the latest guest result. The
[original DINE.DRV kit](../../programs/win95/dine_drv/README.md) and
[GPU display plan](GPU_DISPLAY_PLAN.md) document subsequent 8/16/32-bpp
driver work and evidence. Retest any driver-specific failure on the
revision and configuration being investigated.

PIL already has common PC VGA registers (`pil-pc`), VGA/SVGA VRAM
(`pil-cpu`) and VBE BIOS services (`pil-bios`). Direct DOS uses the
same BIOS and PC device types, but has some different legacy register and
aperture handling. Consolidate those paths incrementally; don't make
application-specific exceptions or introduce a second Windows-only device.

A plain VGA does not decode original CGA/MDA mirrored 6845 ports as
actual CRTC indices. Preserve the existing VGA identity: absent mirror and
vendor-extension probes return FFh/FFFFh, ignore writes, and do not alter
active video state. Real CRTC 3B4/5 and 3D4/5 obey Miscellaneous Output bit
zero. Other unmodelled addresses, including 3BBh and 3DBh-3DDh, retain
strict diagnostics (or the configured ISA PnP read-data handling). This is
not a claim of Hercules or a historical vendor SVGA chipset.

## Regression preconditions

For each change, run the workspace Rust tests, existing VGA/Mandelbrot/pointer
tests and both new COM probes on the same build. Record the commit SHA, DOS
version and emulator/driver configuration. Do not mark visual or Win95 tests
passed from guest readback. A Windows 95 DOS prompt virtualizes I/O and mode
changes; fullscreen and restart in MS-DOS mode are separate test cases.

| Step | Guest test | Host / Windows validation |
|---|---|---|
| G0 baseline | VGATEST /G, /V; DOSPROBE | Known VGA 16-colour pointer and VBE 16/24/32-bit frames |
| G1 CRTC | VGATEST /C; isolated /M | Register state, inactive decode, no stop at 03D1h |
| G2 planar VBE | VGATEST /V | Plane state across register OUT; bank alias and scanout |
| G3 mode state | VGATEST /A | Invalid mode preserves VRAM; mode transitions and actual scanout |
| G4 banked/LFB | VGATEST /V plus a future DPMI LFB tester | Compare banked and linear memory at both ends of every mode |
| G5 VRAM/resolution | VGATEST /V at each capacity | Checked pitch/height/address range, full frame and display start; no alias |
| G6 Win95 drivers | fullscreen/windowed DOS, then desktop driver | Capture failing driver identity, register probes and framebuffer |
| G7 DOS compatibility | DOSPROBE; existing TIMEIT/FACTOR/RECURFIB/MANDVGA | Distinguish DOS service, hardware and host execution differences |

The original first increment covered G1 probe handling, VBE planar register
consistency, mode rejection and viewport/capacity validation. Use the
current test results rather than assuming the historical tests pass. Mode 0Fh remains unsupported. The all-mode Rust regression
checks set/get, geometry, last-byte bank access and linear/banked alias
(where advertised), not complete pixel scanout.

## Capability and VRAM policy

The packed SVGA adapter capacity and supported modes are defined by the
[VRAM code](../../crates/pil-cpu/src/svga_vram.rs) and
[VBE implementation](../../crates/pil-bios/src/vbe.rs). Planar VBE modes
allocate whole 64 KiB banks per plane. Retain the advertised list until
every existing mode has a reference/host scanout baseline. Do not add a resolution
merely because its framebuffer fits a nominal memory size.

For future capability changes, use one validated adapter capability registry shared
by VBE mode-list generation, mode-info and set-mode, using actual configured
VRAM and the implemented pixel formats, pitch and scanout bounds. Make VRAM
configuration explicit in the machine/CLI; audit the bank number, LFB
physical aperture, system RAM overlap, DOS/boot/native paths, save state,
reported memory and allocation/copy cost before increasing the maximum.
`--vram max` is a proposal, not a command promised by this guide; check the CLI help before attempting it.
A maximum setting must advertise only tested modes, with valid pitch and
page counts. Historical chipset profiles retain their hardware limits.
No Win95 driver should be told it has an unsupported vendor chipset.

Missing or incomplete: EGA 0Fh, independent physical LFB guest test,
non-zero display-start/pitch visual tests, full-screen high-resolution
scanout comparisons, driver identification, configurable VRAM, and
additional mode IDs. These require follow-up changes and validation.
