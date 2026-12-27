# Plan: a PC machine layer, booting early Linux, compiled protected-mode code

> **Archived 27 December 2026.** Replaced by the [PC validation plan](../../development/PC_VALIDATION.md) and [shared block compiler](../../development/BLOCK_COMPILER.md).

Tony, 21 November 2026: "Boot early linux and implement the compiled
protected code. First modularize OS layer to have common functionality
available for linux also."

## Where things stand

- **CPU:** protected-mode plan increments 1-10 are done (segmentation,
  paging, rings, call gates, V86, task switches, IDT delivery, XMS).
  test386 runs every POST.
- **Environment:** Dine is a DOS run in Rust, not a booted OS. Its BIOS and
  DOS services answer INT n in real mode only. A protected-mode program
  runs only when it brings its own extender (DOS/4GW, CWSDPMI).
- **Layout:** everything Dine models sits under `mod dos` (src/dos*.rs). One
  struct, `dos::Loaded`, holds both:
  - the hardware: CPU, RAM, segment state, FPU, PIC, PIT, keyboard
    controller, VGA, CMOS/RTC, speaker, Sound Blaster, COM1;
  - DOS: MCB arena, PSP, file handles and drives, EXEC frames, the INT 33h
    mouse driver, XMS, country and break settings.

  The run loop (`run_with_backend`) handles IRQs, ports, the FPU, blocks
  and the CPU, interleaved with DOS's INT n dispatch.
- **Speed:** precompiled forms and blocks cover real-mode 16-bit code only.
  Protected-mode and 32-bit code runs in the PIL interpreter.

A Linux kernel uses no DOS. After its real-mode setup it drives the
hardware itself: PIC, PIT, 8042, CMOS, VGA text memory, a UART, and disk
controllers or a RAM disk. So "common functionality" means a **PC machine**
both can run on: CPU, RAM, devices, firmware (BIOS) and the run loop. DOS
becomes one layer above it, and a booted OS (Linux, or the real FreeDOS
kernel) is another.

## Milestones (one PR each, every existing test passing throughout)

### 1. Machine layer (refactor, no behaviour change)
Done for the crate split (24 November 2026): DOS state in `dos::Dos` (#292),
source folders (`src/pc/`, `src/bios/`, `src/dos/`, `src/host/`, #311),
`pc::Machine` and `Firmware` (#312), the CPU core as `crates/pil-cpu` (#313),
the machine as `crates/pil-pc` (#315), and the BIOS split apart from Dine's
DOS into `crates/pil-bios` (`pil_bios::Bios` implements `Firmware`; Cargo
builds all workspace libraries and the `dine` shared library by default).
See DINE_ARCHITECTURE.md.
- **`pc::Machine`:** CPU, RAM, segment state/image, FPU, decode cache,
  blocks, and the devices: `pc::pic`, `pc::pit`, `pc::kbc` (8042),
  `pc::cmos`, `pc::vga` (text, planar, fonts), `pc::speaker`, `pc::uart`
  (from dos_serial), `pc::sb`.
- **`bios`:** INT 10h, 11h, 12h, 13h, 15h, 16h, 1Ah answered from Machine
  state alone, so a booted OS's real-mode code can call them too.
- **`dos::Dos`:** the rest: arena, PSP, files/drives, EXEC, XMS, INT 33h
  driver, NLS, config. `dos::Loaded` becomes `Machine` plus `Dos`.
- **Run loop:** `pc::run` steps the machine (IRQs, ports, blocks, CPU) and
  asks a `Firmware` trait about INT n and private entries. Dine's DOS
  implements it; plain BIOS firmware implements it for a booted OS.
- **Rename only:** module moves stay in `src/` paths that git can follow;
  public front ends (pil flags, Dine ABI, session protocol) stay as they
  are.

### 2. Booting a disk image through the BIOS
Done (22 November 2026, `feat/bios-boot-20261122`; FreeDOS kernel verified
24 November 2026): MCC Interim's LILO reaches `boot:` and loads Linux 0.99pl10,
and FreeDOS 1.4 (`FD14LITE.img`, `KERNEL.SYS` 2043 -> `HimemX 3.38` with 46
disk buffers in HMA -> `FreeCom 0.86` -> `FDAUTO.BAT` and the installer TUI)
boots on `pil-bios` after adding `INT 1Ah AH=01h` (set tick counter) and
`INT 10h AX=1101h/1102h/1104h` (ROM font load). Usage: docs/BOOT.md.

- **`pil --boot IMAGE`:** the boot sector at 0000:7C00, DL=00h/80h.
- **INT 13h on the image:** AH 00, 02, 03, 08, 15, 41/42/48 (LBA), with
  geometry for floppy sizes and a hard-disk translation; INT 19h; INT 12h;
  INT 15h AX=E820h, now needed.
- **First target:** boot the real FreeDOS kernel from FD14LITE.img (KERNEL.SYS,
  then FreeCOM). This proves the boot path without Linux and gives a real
  DOS kernel next to Dine's own DOS.

### 3. Hardware a protected-mode OS drives itself
Partly done (22 November 2026, `feat/pc-devices-20261122`): keyboard
commands, absent UARTs, ISA open bus when booted, the diskette controller
with DMA channel 2 and IRQ6, and a TLB. Linux 0.99 initializes its drivers
and reads its root floppy. Not done: the 8042 controller commands beyond
A20/reset, the AT hard-disk controller.

- **IRQs:** every IRQ 0-15 through the PIC to the IDT, real and protected
  mode (today only IRQ0/1/5/7 and the mouse callback reach guests).
- **8042:** command byte, self-test, output port (A20, reset through
  port 92h and FEh), keyboard enable/disable, scan code set 1 translation.
- **Console:** VGA/EGA text memory and the 8042 keyboard. Kernels before
  2.1 have no serial console.
- **Floppy disks:** the floppy controller (8272/82077 at 3F0h-3F7h:
  specify, recalibrate, seek, read/write data, sense interrupt; IRQ6),
  8237 DMA channel 2 and the CMOS floppy types. The early kernels read
  their root floppy through it; they have no initrd.
- **Hard disks:** later, the AT hard-disk controller (1F0h-1F7h, IRQ14).
- **HLT** in protected mode idles until the next IRQ.

### 4. Early Linux: MCC Interim
Reached (22 November 2026, `feat/pc-devices-20261122`): Linux 0.99.10
mounts the root floppy and MCC's install menu waits at its prompt, after
about 1.5 billion guest steps (10.5 minutes headless).

- **Target (Tony's choice):** MCC Interim Linux (Manchester Computing
  Centre, 1992-93), Linux 0.97-0.99 on a boot floppy and a root floppy, 386
  only, minix file system.
- **Boot:** the kernel's own boot sector loads it through BIOS INT 13h
  (milestone 2). The kernel then switches to protected mode and reads the
  root floppy through the floppy controller (milestone 3), asking for a
  disk swap on the console.
- **Media:** user-supplied, or downloaded from a Linux history archive with
  permission. Never in the repository.
- **Chosen image (21 November 2026):** MCC Interim 0.99.p10+ `boot.gz`
  (878,864 bytes, 9 July 1993) from the Manchester mirror,
  `debian.man.ac.uk/non-debian/mcc-interim/old/0.99.p10+/images/`, kept
  locally in the git-ignored `images/mcc-interim/`.
  - SHA256 of `boot.gz`:
    74610555a78d0ff7dcea2da121d2653c5443dc83637990a449c24efbfa9084e8.
  - Unpacked, it is a 1,228,800-byte 1.2 MB 5.25" floppy (80 cylinders,
    2 heads, 15 sectors), so the CMOS reports drive A: as type 2.
  - LILO is in its boot sector. LILO reads the kernel through BIOS INT 13h
    and prints `boot:` through INT 10h, then waits on INT 16h. Enter boots
    the floppy as a read-only `/` with MCC's install menu.
  - The kernel then reads the same floppy through the floppy controller
    (/dev/fd0); no disk swap is needed.
- **Done when:** the root floppy mounts and a shell answers on the console.
- **Done (23 November 2026), hard disk:** the AT hard-disk controller
  (1F0h-1F7h, 3F6h, IRQ14), the INT 41h table and CMOS types. MCC's menu
  partitions, formats (Minix) and installs Base onto a 40 MB image; booting
  the diskette with `rw root=301` runs Linux from /dev/hda1 to a root shell.
  Packages beyond Base need MCC's other disks.
- **Done (23 November 2026), MCC Interim 1.0+ (Linux 1.0.4):** from the
  oldlinux repository (github.com/youngd24/oldlinux, mcc-linux/MCC-1.0, the
  only MCC release there; no svgalib or X server in it). Boot and root
  disks: the diskette change line and a disk change in the probe and the
  console; 8042 ADh/AEh; open-bus word probes and unused Sound Blaster
  addresses. Installed onto an ext2 /dev/hda1 and booted with `ro
  root=301` to a root login.
- **Next:** MCC's package floppies (raw tar streams on the GoTek images,
  read from drive B: or after a reboot), then svgalib (Tony's choice over
  X, 23 November 2026), which needs a Linux with svgalib from elsewhere.
- **Later:** Linux 2.0/2.2 with an initrd and a serial console. Linux 3.8
  and later dropped the 386.

### 5. Compiled protected-mode code
- **Done (23 November 2026), blocks with paging:** blocks are planned in
  protected mode and with paging, keyed by linear address as before. Under
  paging a block stays in one page. Code stamps (blocks and the decode
  cache) record the bus address the code was found at; each check
  translates the linear address again with the current CR3 and CPL (a TLB
  hit, or a walk that sets the accessed bits a fetch sets) and compares it,
  then the 64-byte line counters of that bus range. A changed mapping, a
  fault, or a write to the code (through any alias) replans the block. In
  real and V86 mode the old linear exclusions stay; elsewhere video memory
  and the ROM/BIOS area (by bus address) never join a block.
  MCC Interim to its menu: about 80 s -> 11 s (200 million steps).
- **Done (25 November 2026), forms:** `form_machines` enumerates 16-bit
  real mode, 32-bit protected mode with a 32-bit stack, 16-bit ring-3
  protected mode and real mode with a 32-bit stack, plus `[ESP]` SIB
  addressing (`5,369` unique forms in `crates/pil-cpu/src/precompiled/forms.rs`).
  Raw ROM runs (`--run-rom`) also execute blocks across RAM and ROM,
  excluding only video MMIO (`A0000h..BFFFFh`).
- **Checks:** the paged 32-bit boot-sector fixture in
  `tests/unit/precompiled.rs` runs slice by slice against the interpreter
  with zero interpreter fallbacks (`Mode::Required`); a real-to-protected
  ROM fixture checks RAM+ROM blocks (`CALL`/`LEAVE`/`ARPL`/`LSL`);
  `test386` finishes all 33 POST stages (`76,115,423` instructions) with
  bit-for-bit identical output and counts with blocks on vs `PIL_PRECOMPILED=off`
  (33.8 s -> 6.1 s); MCC Interim 0.99 boots to its menu (`200M` steps) in
  `PIL_PRECOMPILED=required` with zero fallbacks (64.1 s -> 9.6 s).

## After the plan: comparison software (24-25 November 2026)
MCC 1.0+ installs gcc 2.5.8 from tar diskettes and compiles
programs/linux/mandel.c, timed in the guest (docs/BOOT.md, tools/mcc).
Done (25 November 2026): x87 escapes and WAIT run inside blocks, exiting
at once on `ERROR#` or `BUSY#`/`#NM`/faults (`mandel f 100`: about 3.7M ->
28.4M steps/s, `44.51M` steps in `1.57 s`; `mandel i 500`: 33.1M steps/s,
`205.51M` steps in `6.21 s`), and unmasked 80387 invalid-operation, stack
fault, denormal, zero-divide, overflow (bias `-24576`), underflow (bias
`+24576`) and precision exceptions signal `ERROR#` / `IRQ13` with no-wait
`FNINIT`/`FNCLEX`/`FNSTSW`/`FNSTCW`/`FNSTENV`/`FNSAVE` bypassing `BUSY#`.
svgalib 1.1 builds from source in the guest; its VGA driver sets modes
through the registers, which a booted machine now follows (vgatest 5 and
4, vgamand in 320x200x256 and 640x480x16). Open: mode X (vgatest 6-8),
the 2-colour modes, SVGA chipsets, then X.

## Next Linux targets: Microcore and Tiny Core (`0.40` -> `0.50+`)

### Observed Tiny Core shell boot

A Windows host run reached the interactive `tc@box:/$` shell with
`6.18.35-tinycore` and 256 MiB of guest RAM. The reported `dmesg` screens
show an 80×25 VGA console, one CPU, the secondary ATAPI CD-ROM as `sr0`,
`/init`, zram swap and SquashFS. This verifies a text console boot. The
screens do not establish graphical desktop support or an elapsed boot time.

The clocksource watchdog marked the early TSC unstable after PIT calibration.
The kernel also reported CMOV without FXSR and missing ACPI tables. Keep
these open for separate investigation. The i8042 keylock warning matches
a low bit 4 at port 64h. The booted controller now reports the unlocked
switch independently of keyboard and auxiliary data availability.

To collect another screen of `dmesg | more` on Windows, press Menu then
Esc, Shift-drag the desired text and press Ctrl+Shift+C before paging.

### VGA option ROM and Xvesa

Tiny Core's Xvesa rejected the INT 10h vector at `F000:F030` before
enumerating modes. Its VM86 monitor accepts interrupt targets in the
linear range `C0000h..EFFFFh`. The BIOS now publishes `C000:6000` in a
checksummed 32 KiB VGA ROM. The legacy entry remains callable. Both use
the same generated handler and BIOS services.

The VM86 regression reads the IVT, omits the system BIOS mapping and
checks the VBE controller response and return frame. For a live check,
boot a fresh guest, run `Xvesa -listmodes`, check for 1024×768 at 32 bpp,
then run `startx`. Record mode listing and desktop startup separately.

### Hardware targets

Once the 486DX + PC platform (`0.40`) is in place, Microcore and Tiny Core Linux
give clean, modern-toolchain targets whose documented hardware floor matches
PIL's 486DX and post-486 milestones:

- **Upstream hardware targets:**
  - **Microcore (`Core`):** minimum **i486DX** (with FPU) and **28 MiB** RAM
    (`--cpu 486dx --ram 32`, BusyBox shell over VGA text or COM1
    `console=ttyS0`).
  - **Tiny Core:** minimum **i486DX** and **46 MiB** RAM (`--cpu 486dx --ram 64`,
    `Xvesa` / `vesafb` over VBE 2.0 LFB); recommended **Pentium II + 128 MiB RAM +
    swap** (`0.50+` `i686`/MMX profile plus an LBA28 swap disk).
- **Generic PC/BIOS prerequisites (no distro-specific code):**
  - Configurable `--ram` + `INT 15h AX=E820h` (`feat/configurable-ram-e820`)
    and 486DX Stage 5 `CPUID` + precompiled 486 forms (`feat/486dx-stage5-cpuid`).
  - **Boot medium:** ATAPI CD-ROM on secondary IDE (El Torito ISO boot + ISO
    9660 data reads) and/or an optional direct Linux `bzImage` + `initrd` boot
    helper (`vmlinuz` + `core.gz`) alongside the existing ATA + `INT 13h` LBA
    disk path.
  - Clean open-bus / not-present responses on PCI (`0CF8h`/`0CFCh`) and
    ACPI/APIC probes, plus VBE 2.0 LFB mode queries and COM1 serial or optional
    PS/2 AUX mouse input for graphical Tiny Core.
- **Stepping stone:** verify Microcore (`Core`) first and prefer an earlier
  486-era Tiny Core release before newer 6.x kernels to keep `core.gz`
  initramfs decompression and boot iteration fast.

## Principles
- **Program independence:** PIL and Dine stay program-independent. Every
  device follows its datasheet or the documented PC/AT behaviour, tested
  with original fixtures. No kernel- or distribution-specific code.
- **Host independence:** no architecture conditionals; Windows and
  Linux/Termux hosts as today.
- **Second ISA:** a "canary" ISA to test processor independence of the
  machine layer can follow milestone 1. It is not part of this plan.
