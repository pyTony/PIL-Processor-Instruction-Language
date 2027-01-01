# Booting a disk image

Use `--dos-console` for interactive boots. The headless `--boot-probe`
examples require the `development` feature, enabled by default on dev.
The runtime export omits the probe.

`pil` can start the PC from a disk image, without Dine's own DOS: the BIOS
reads the boot sector to 0000:7C00 and runs it, and from then on only BIOS
services answer INT n. Whatever the disk carries (a DOS kernel, a boot loader
and Linux) runs as on a PC.

```powershell
pil --dos-console --boot images/mcc-interim/boot
```
```powershell
pil --boot-probe images/mcc-interim/boot --steps 200000000 --keys "\r"
```

The historical MCC Interim (Linux 0.99.10) boot test reached its install
menu within the stated step budget. Its elapsed time is host/build dependent;
record the actual result for a new run.

- `--dos-console --boot IMAGE` (or `--boot-hd IMAGE` for a fixed-disk
  image) opens the usual console: the Dine window on Windows, the terminal
  with `--tty`, or an X11 window with `--window` on Linux and Termux:X11
  (build with `--features x11`, see [DOS_CONSOLE.md](DOS_CONSOLE.md#linux-and-termuxx11-window)).
  `--hd-image DISK` adds a fixed disk (drive 80h, `/dev/hda`)
  next to a `--boot` diskette. `--cdrom ISO` attaches a read-only data CD
  when booting a fixed disk or diskette.
- `--boot-probe IMAGE [--hd] [--cdrom ISO] [--hd-image DISK] [--steps N] [--keys TEXT]
  [--keys-after N] [--type STEPS:TEXT]... [--ram MB] [--guest-keymap us|uk|fi]` runs
  headless and prints the text screen and why the run stopped. `--keys` is typed when the program
  first waits for a key, or after `--keys-after` steps (default 5,000,000)
  for a loader that polls the keyboard. Each `--type` is typed once the run
  has made STEPS steps (an operating system idles in its own loop, so the
  probe cannot see it wait). `\r` is Enter; text is typed on the keys of
  the `--guest-keymap` layout (US unless given), with Shift and AltGr
  where it needs them.
- `--boot-probe ... --change-floppy STEPS:IMAGE` (repeatable) puts another
  diskette of the same format into drive A: once the run has made STEPS
  steps. `--dos-console --boot IMAGE --floppy IMAGE2 [--floppy IMAGE3]...`
  gives the console the other diskettes: Ctrl+Shift+F1 changes to the next,
  Ctrl+Shift+F2 back to the previous. Either way the drive's change line
  goes active (FDC 3F7h bit 7 until the head steps; INT 13h AH=16h returns
  06h once), as when a hand changes the disk.
- `--mouse` (console, and `mouse on` in `--boot-probe --script`) attaches a
  Microsoft 2-button serial mouse to COM1 (`3F8h`, IRQ4) when booting a disk.
  Window mouse events route to the active PS/2 device when enabled,
  otherwise to COM1. With the serial driver active, COM1 receives relative
  3-byte Microsoft packets (`Shift`+right-click opens the host menu).
  This automatic routing is distinct from host cursor visibility.
- `--net` enables the RTL8139 adapter. Check [driver binding and BARs](RTL8139_TRACE.md).
- `--rtc-year YEAR` (console and probe, 1980-2099) runs the real-time
  clock in that year using the host's date and time. Some early Linux
  builds interpret the CMOS two-digit year in the wrong century; for
  example, Linux 0.99 can interpret a modern year as a date before 1970.
  Use `--rtc-year 1993` for a period-appropriate date when testing it.
- `pil-files --new-hd-image FILE MEGABYTES` creates an empty fixed-disk image of
  whole cylinders (16 heads, 63 sectors; 1-504 MB). It refuses an existing
  file.
- `--hd-folder DIR` (console and probe) adds a host folder as a fixed
  disk, the next one after the boot disk and `--hd-image`: drive 81h and
  `/dev/hdb` next to a hard disk, else 80h and `/dev/hda`. See "A host
  folder as a disk" below.

Floppy images are recognised by size (160K-2.88M PC formats); a fixed-disk
image is read as 16 heads and 63 sectors per track. A diskette's writes stay
in memory in the boot-probe path. **Ordinary writable fixed-disk writes
go back to the backing file**; keep a copy of any image you want to preserve.
Use `--cow` for volatile changes or `--cow-persist` for a persistent
sidecar journal instead of changing the fixed-disk image. Read-only and
sparse VMDK media require the appropriate overlay mode. See
[configuration and disk-write modes](DOS_CONFIG.md#disposable-hard-disk-sessions).
Images are local files and stay out of the repository (`images/` is git-ignored).

Installing MCC Interim onto a hard disk (on the console; the same keys work
through `--boot-probe --type`):

```powershell
pil-files --new-hd-image images/mcc-interim/hd40.img 40
```
```powershell
pil --dos-console --boot images/mcc-interim/boot --hd-image images/mcc-interim/hd40.img
```

Enter at `boot:`, then in MCC's menu: `f` (fdisk on /dev/hda: `n`, `p`,
`1`, cylinders 1 to the last, `w`; answer `n` to the reboot question), `m`
(a Minix file system with long names on /dev/hda1), `i` (install Base onto
/dev/hda1, no swap, no other partition) and `y` to reboot. Booting the
diskette again with `rw root=301` at `boot:` mounts /dev/hda1 as `/`; `7`
skips the package floppies and `root` logs in. Add `--rtc-year 1993` to
the console command for a working clock.

## Display discovery and VGA copies

A booted PC exposes PCI bus 0 through configuration mechanism 1 (CF8h/CFCh)
and INT 1Ah, independently of `--net`. The host bridge is at 00:00.0,
PIIX3 IDE at 00:01.0 when a fixed disk or CD is attached, VGA at 00:02.0 (class 030000h, synthetic ID
FFFE:5049), optional [RTL8139](RTL8139_TRACE.md) at 00:03.0 and
[AC’97 audio](PCI_AUDIO.md) at 00:04.0. The PCI BIOS implements
installation check, find device/class and byte, word and dword configuration
reads and writes. The display has no IRQ. BAR0 maps the same prefetchable
4 MiB as VBE, initially at E0000000h. The guest can probe its size, disable
linear memory decoding, or move it on 4 MiB boundaries between 40000000h
and EFC00000h. Legacy VGA ports and the bank window remain available.

ACPI PCI0 `_CRS` describes bus numbers, legacy IDE ports, PCI I/O,
VGA memory and MMIO windows. Its `_PRT` uses the BIOS `$PIR` routes.
IDE uses compatibility ports and IRQ14/15. ATA data transfers support
32-bit PIO. See [PC devices](development/PC_DEVICES.md).

INT 10h AX=4F15h reports DDC2 for controller 0. BL=1, CX=DX=0 reads the
128-byte EDID 1.3 base block into ES:DI. PIL Display advertises 1024×768
at 60 Hz as its preferred timing. It uses a fixed virtual identity and
does not read the host monitor. This is a BIOS interface. There is no
physical I²C bus or vendor-specific accelerated graphics driver.

Forward 32-bit-address REP runs can batch planar STOSB fills and VGA
write-mode 1 MOVSB copies using the plane mask and latches. Other planar
copies, rightward overlapping copies, chain-4 and watched transfers keep
the scalar path. The existing RAM and linear framebuffer fast paths can
also run while a legacy video aperture is mapped. To compare 50,000
80-byte scanlines in a release build, run
`cargo test --locked --release -p pil-cpu --features compact-interpreter planar_blit_timing -- --ignored --nocapture`.
This measures the memory operations only.

For a guest check, boot without networking and inspect the PCI class,
driver name and available display modes. In a Linux guest with pciutils
use `lspci -nn`. In ReactOS check Display Properties and `sc query VBE`.
Driver selection and EDID consumption depend on the guest. Compare
desktop icons and window redraws at the same resolution and colour depth.

## Installing MCC Interim 1.0+ (Linux 1.0.4) step by step

MCC Interim 1.0+ (Linux 1.0.4, March 1994) is the MCC release in the
oldlinux repository (github.com/youngd24/oldlinux, folder
`mcc-linux/MCC-1.0`). It comes as a boot disk and a root disk, 1.2 MB each:
`nocdboot.gz` and `root.gz` in its `images` folder, gunzipped. (The copies
in `mcc-linux/images/bootroot` are padded to 1.44 MB for a GoTek; use the
1.2 MB ones.) The images stay local, in the git-ignored `images` folder.

**1. Get the two diskettes.** From the checkout's folder, in PowerShell:

```powershell
New-Item -ItemType Directory -Force images\mcc-1.0 | Out-Null
$base = "https://github.com/youngd24/oldlinux/raw/main/mcc-linux/MCC-1.0/images"
foreach ($n in "nocdboot", "root") {
  Invoke-WebRequest "$base/$n.gz" -OutFile "images\mcc-1.0\$n.gz"
  $in = New-Object IO.Compression.GZipStream([IO.File]::OpenRead((Join-Path $PWD "images\mcc-1.0\$n.gz")), [IO.Compression.CompressionMode]::Decompress)
  $out = [IO.File]::Create((Join-Path $PWD "images\mcc-1.0\$n"))
  $in.CopyTo($out); $out.Close(); $in.Close()
}
Get-FileHash images\mcc-1.0\nocdboot, images\mcc-1.0\root
```

In sh:

```sh
mkdir -p images/mcc-1.0 && cd images/mcc-1.0
base=https://github.com/youngd24/oldlinux/raw/main/mcc-linux/MCC-1.0/images
curl -LO $base/nocdboot.gz && curl -LO $base/root.gz
gunzip -k nocdboot.gz root.gz && sha256sum nocdboot root && cd ../..
```

Both files are 1,228,800 bytes. SHA256: `nocdboot` 9ae65a42...b59048c,
`root` 0959510f...a3f9f.

**2. Make an empty 40 MB hard disk** (it refuses a file that exists):

```powershell
pil-files --new-hd-image images/mcc-1.0/hd40.img 40
```

**3. Start the boot disk with the root disk and the hard disk** (the same
command in sh; on Windows it opens the Dine window):

```powershell
pil --dos-console --boot images/mcc-1.0/nocdboot --floppy images/mcc-1.0/root --hd-image images/mcc-1.0/hd40.img --rtc-year 1994
```

`--rtc-year 1994` gives Linux 1.0 a clock it can read (without it the
prompt shows 23:59:59).

**4. Boot the installer.** At LILO's `boot:` type `ramdisk` and Enter. The
kernel loads the boot disk into a RAM disk and then asks for the root
disk: press **Ctrl+Shift+F1** (drive A: gets the next diskette, `root`),
then Enter. "VFS: Disk change detected" and the install menu follow
(`f`, `s`, `a`, `m`, `i`, `c`, `e`, `r`, `q` and a `?` prompt).

**5. Partition the disk: `f`.** The answers, each followed by Enter:

| Question | Answer |
|---|---|
| Run fdisk on (block device; default = /dev/hda) | Enter |
| Command (m for help) | `n` (new partition) |
| e extended / p primary | `p` |
| Partition number (1-4) | `1` |
| First cylinder | `1` |
| Last cylinder | `81` (the last one of a 40 MB image) |
| Command (m for help) | `w` (write and leave) |

The kernel prints `hda: hda1` and the menu comes back.

**6. Make the file system: `m`.**

| Question | Answer |
|---|---|
| WARNING: This will destroy any files on this partition. Do you want to continue | `y` |
| Run mkfs on (block device; default = /dev/hda1) | Enter |
| Create an ext2 file system | `y` |

**7. Install Base: `i`.**

| Question | Answer |
|---|---|
| This file system is on (block device; default = /dev/hda1) | Enter |
| Does this device contain an ext2 file system | `y` |
| Do you wish to have a swap device | `n` (see below) |
| Is there another partition you wish to mount? ... type 'n' | `n` |

Base is copied from the root disk and its CRCs checked ("Verifying
Base.crc", "Verifying base.crc"); this takes a few minutes. Then:

| Question | Answer |
|---|---|
| Do you wish to change the default keyboard map | `n` keeps MCC's UK map; `y` lets you pick one (Finnish is `fi-latin1`) |
| Do you wish to install networking software | `n` |
| Would you like LILO to install a boot program now? | `n` |
| Which drive will you use to install Linux packages | `7` (none for now) |
| Reboot the system now | close the window instead |

Answer `n` to the swap question: the installer's default swap device is
/dev/hda5, which this disk does not have, so `y` writes a swap line for a
partition that does not exist into /etc/fstab. Every boot then prints
"harddisk I/O error, dev 0305, sector 0" and "Unable to find swap-space
signature" twice (/etc/bcheckrc and /etc/rc both run `swapon -a`). Linux
refuses a read past a partition's end before it reaches the disk
controller, so a PC of the time printed the same; it does no harm. To
remove it, at the root prompt: `grep -v hda5 /etc/fstab > /tmp/f; cp
/tmp/f /etc/fstab`. A real swap partition would need a second partition
from fdisk (type 82, `t`) and the menu's `s` before `i`.

**8. Boot Linux from the hard disk.** The installed system is on
/dev/hda1, but there is no LILO on the hard disk, so the boot disk loads
the kernel:

```powershell
pil --dos-console --boot images/mcc-1.0/nocdboot --hd-image images/mcc-1.0/hd40.img --rtc-year 1994
```

At `boot:` type `ro root=301` and Enter (301 is /dev/hda1; the kernel
mounts it read-only, /etc/bcheckrc checks it and mounts it read-write).
At `linux login:` type `root` (no password). `uname -a`, `df`, `ls /`,
`free` and `date` answer.

The hard disk image keeps every write, as a disk does: copy
`hd40.img` after a step you want to come back to.

**Typing and pasting.** Keys typed in the window reach Linux as the
physical keys pressed, so Linux's own keymap decides the character, as on
a PC with that keyboard. A paste (right-click menu, Ctrl+Shift+V,
Shift+Insert) has only characters, so in a booted machine it is typed on
the keys of the layout given by `--guest-keymap us|uk|fi` (default `us`):
give the layout of the keymap Linux has loaded (`fi` after choosing
`fi-latin1`; `uk` for MCC's default map; for plain letters, digits and
`-` `/` `.` `,` `=` `;` US and UK agree). `--boot-probe ... --type` types
the same way.

### Scripted runs: install, gcc 2.5.8 and a timed Mandelbrot

`pil --boot-probe IMAGE --script FILE` runs a headless machine through a
script, one step per line (`#` starts a comment):

| Step | Meaning |
|---|---|
| `run N` | run N steps (`_` separators allowed) |
| `type TEXT` | type TEXT (`\r` or `\n` is Enter, `\t` Tab, `\s` a space, `\b` Backspace, `\e` Esc, `\\` a backslash) |
| `prompt TEXT` | wait until the screen changed after the last `type` and its last line ends with TEXT |
| `screen TEXT` | wait until TEXT is anywhere on the screen |
| `floppy IMAGE` | change the diskette (same format) |
| `show` | print the screen |
| `mark NAME` | print the steps and host seconds since the last mark |
| `shot FILE` | write the graphics screen as a P6 PPM (a text screen stops the script) |
| `mouse on` | attach a Microsoft serial mouse to COM1 (before running) |
| `mouse DX DY B` | send serial mouse motion `DX DY` and buttons `B` (`0..3`) |

The output streams as the script runs. A script ends at its last step,
at `--steps` or when the guest waits for a key no step will give.
`--script` replaces `--keys`, `--type` and `--change-floppy`.

`pil-files --new-tar-floppy IMAGE [--size 360|720|1200|1440|2880] FILE...`
writes a diskette image that holds one ustar archive with the files (by
their names, without folders). Linux reads it with
`cpio -imV -H ustar </dev/fd0`; that is how packages reach MCC before a
network or a host folder. The MCC 1.0+ packages are in
`mcc-linux/MCC-1.0/packages` of github.com/youngd24/oldlinux:
gcca.tgz (SHA256 caf7ac51...c7eb) and gccb.tgz (445e35d6...dffdf),
554,454 and 825,727 bytes, so each fits one 1.2 MB diskette.

From the checkout's root folder, with `nocdboot`, `root`, `gcca.tgz` and
`gccb.tgz` in images/mcc-1.0 (git-ignored), PowerShell:

```powershell
cargo build --release --locked
$pil = ".\target\release\pil.exe"
& .\target\release\pil-files.exe --new-tar-floppy images/mcc-1.0/gcca.flp images/mcc-1.0/gcca.tgz programs/linux/mandel.c
& .\target\release\pil-files.exe --new-tar-floppy images/mcc-1.0/gccb.flp images/mcc-1.0/gccb.tgz
& .\target\release\pil-files.exe --new-hd-image images/mcc-1.0/hd40.img 40
& $pil --boot-probe images/mcc-1.0/nocdboot --hd-image images/mcc-1.0/hd40.img --script tools/mcc/install.txt --steps 4000000000 --rtc-year 1994
& $pil --boot-probe images/mcc-1.0/nocdboot --hd-image images/mcc-1.0/hd40.img --script tools/mcc/gcc.txt --steps 4000000000 --rtc-year 1994
& $pil --boot-probe images/mcc-1.0/nocdboot --hd-image images/mcc-1.0/hd40.img --script tools/mcc/mandel.txt --fpu 80387 --steps 9000000000 --rtc-year 1994
```

sh (Linux, Termux): the same lines with `pil=target/release/pil` and
`$pil` in place of `& $pil`. The hard disk image keeps what each script
wrote, so copy it between stages to repeat one.

- tools/mcc/install.txt: fdisk (one Linux partition), mkfs (ext2 on
  /dev/hda1), install Base (CRC checked), no swap, LILO or packages.
- tools/mcc/gcc.txt: boots `ro root=301`, logs in as root, unpacks each
  diskette at `/` and runs `mccinstall gcca.tgz` and `gccb.tgz` (CRCs
  checked), then `gcc -v` (gcc version 2.5.8).
- tools/mcc/mandel.txt: copies programs/linux/mandel.c into /tmp,
  `time gcc -O2 -o mandel mandel.c`, then `./mandel i 1` (the picture),
  `time ./mandel i 500` (fixed point, as MANDEL.COM) and
  `time ./mandel f 100` (double precision).

### svgalib 1.1: vgatest and a Mandelbrot in 256 and 16 colours

MCC 1.0 has no svgalib, so it is built from source in the guest with
gcc 2.5.8: svgalib111.tar.gz (svgalib 1.1, May 1994; SHA256 ea7b2157...
df86, 305,979 bytes) from `slackware/slackware-2.0.0/source/d/svgalib` of
github.com/youngd24/oldlinux. svgalib sets modes through the VGA registers
itself (see the register list below), with `chipset VGA` in
/usr/local/lib/libvga.config. After gcc.txt, PowerShell:

```powershell
python tools/mcc/ustar_repack.py images/mcc-1.0/svgalib111.tar.gz images/mcc-1.0/svga.tgz
& .\target\release\pil-files.exe --new-tar-floppy images/mcc-1.0/svga.flp images/mcc-1.0/svga.tgz tools/mcc/svgabld.sh programs/linux/vgamand.c
& $pil --boot-probe images/mcc-1.0/nocdboot --hd-image images/mcc-1.0/hd40.img --script tools/mcc/svgalib.txt --fpu 80387 --steps 4000000000 --rtc-year 1994
& $pil --boot-probe images/mcc-1.0/nocdboot --hd-image images/mcc-1.0/hd40.img --script tools/mcc/vgatest.txt --fpu 80387 --steps 3000000000 --rtc-year 1994
& $pil --boot-probe images/mcc-1.0/nocdboot --hd-image images/mcc-1.0/hd40.img --script tools/mcc/vgamand.txt --fpu 80387 --steps 3000000000 --rtc-year 1994
```

sh: `python3` and `$pil` as above. ustar_repack.py rewrites the archive
as ustar owned by root, which MCC's cpio reads.

- tools/mcc/svgalib.txt runs tools/mcc/svgabld.sh: libvga.a into
  /usr/lib with its headers in /usr/include, vgatest into /usr/local/bin,
  vgamand into /tmp (7 minutes in the guest, 440 s host time).
- tools/mcc/vgatest.txt: vgatest mode 5 (320x200x256) and 4 (640x480x16),
  a screenshot of each (vgatest-5.ppm, vgatest-4.ppm), back to text.
- tools/mcc/vgamand.txt: programs/linux/vgamand.c in both modes, with
  screenshots; it prints the times() ticks and the sum of the iteration
  counts after returning to text (1104757 and 5294314, as on the host).

`--fpu 80387` gives the booted machine the 80387 with its AT error path:
an unmasked exception sets the busy latch and raises IRQ13; FWAIT and the
next coprocessor instruction wait until OUT F0h clears it. Linux 1.0
checks this at boot ("Checking 386/387 coupling... Ok, fpu using irq13
error reporting."). Without it, Linux emulates the coprocessor itself.

## Booting a hard disk with the installation CD attached

To resume an interrupted installation, close the emulator and make a backup
of the fixed disk image. Once the disk has a bootable system, use
`--boot-hd` for that disk and `--cdrom` for the installation media.

```powershell
pil --dos-console --window --config pildos.conf --boot-hd images/system.img --cdrom "images/setup disc.iso"
```

The hard disk remains BIOS drive `80h`, including after an INT 19h restart.
The CD is read-only at `E0h` and on the secondary IDE channel. The secondary
ATAPI master is present with an empty tray when a fixed disk or CD is
attached. Insert, swap or eject data media from the host CD-ROM menu;
the guest must process the media-change notification. The guest needs
a CD driver to assign a drive letter. A DOS boot may need both an ATAPI
driver and MSCDEX. Whether Setup resumes depends on what it saved.

`--cdrom` accepts a single ISO 9660 image with or without a boot catalog.
It also works with a floppy boot and the headless probe.

```powershell
pil --dos-console --boot images/boot.img --hd-image images/system.img --cdrom images/setup.iso
pil --boot-probe images/system.img --hd --cdrom images/setup.iso --steps 1000000
```

### Check an interrupted installation before retrying

After the guest has stopped and PIL has closed the image, keep a backup.
Use the current image to check what Setup left behind. Both commands open
the image read-only and run no guest code.

```powershell
pil-files --check-hd images/system.img
pil-files --dos-read images/system.img SETUPLOG.TXT setup-log.txt
```

The second command applies to a FAT12 or FAT16 disk with that file in the
root. Choose a new output name for each attempt. The log can contain personal
details. Review it before sharing.

`--check-hd` assumes a raw MBR disk with 512-byte sectors. It reports the
four primary slots in use, active flags, bounds, and sector signatures. It
recognizes an immediate `INT 18h` or an initial short or near jump to one.
A partition can have a valid `55 AA` signature and still contain this
placeholder. Booting it invokes the BIOS boot failure service. PIL has no
ROM BASIC, so the monitor stops at the call unless a guest hook handles it.

For supported FAT layouts the report samples only the first root directory
sector for short names with the system attribute. Files may exist elsewhere.
The check cannot verify an arbitrary loader or establish that Setup finished.
If the disk still has a placeholder, boot the original installation media
with `--boot` and attach a copy of the disk with `--hd-image` to investigate
recovery. Preserve the original before trying a fresh installation.

## Booting a CD with two fixed disks

Booting an El Torito ISO with `--boot` uses the only CD drive, so omit
`--cdrom` in that case. The ISO remains available to a guest CD driver as the secondary
IDE master (170h–177h, 376h, IRQ15), including during floppy emulation.
The read-only drive supports 12-byte ATAPI packets, programmed I/O, one
data track and 2048-byte sectors. The model supports an empty tray and
media changes. Audio, DMA and raw-sector reads are outside this model.
The driver and guest choose the CD letter.

With an existing fixed disk and a configuration containing `D=driveD`, run

```powershell
pil --dos-console --window --config pildos.conf --boot images/setup.iso --hd-image images/system.img
```

An explicit `--config FILE` on the console or boot probe shares the D folder
as the second fixed disk when exactly one fixed disk precedes it. The path
is relative to the configuration file. A folder passed with `--hd-folder`
takes priority. An automatically discovered configuration alone does not
share a folder with a booted guest. The boot probe also reads CPU, FPU and
RAM defaults from an explicit configuration. Command-line values take priority.
The guest needs a partition and filesystem on the first disk for a DOS C drive.

Save work and flush guest disk buffers before using **Ctrl+Shift+M** or
**Shift+right-click** to change the second disk. Mounting or unmounting a
folder restarts the guest from the original boot media. The old folder is
written back first. The change lasts for this console session.

## A host folder as a disk

A booted system reads sectors, so `--hd-folder DIR` lays the folder out as
a real disk: a partition table with one primary FAT16 partition (type 04h;
06h when the folder needs more than 32 MB) holding the folder's files and
subdirectories. VFAT-aware guests see the original host names and case.
DOS programs retain the same 8.3 aliases as Dine's `--mount` (BASIS~N for
long names). Names that conflict or cannot be represented on VFAT appear
only under their short aliases. Restart the guest to rebuild a mounted
folder after updating PIL. The disk has 65 cylinders (32 MB)
or as many as the folder needs plus 16 MB free, up to 504 MB; at most
8,000 entries, 511 in the top folder, 64 MiB a file and 384 MiB in all.
PIL reports and skips host entries with reserved DOS device names such as
`LPT1` or `NUL.txt` before opening them. If a guest creates a reserved name,
PIL skips the reserved guest entry during host write-back, copies other safe
files, and retains the temporary disk image for recovery. The summary names
the skipped entry and the saved image. No host file called `LPT1` or similar
device name is created, and the guest's data is not silently discarded.

Linux mounts it with its msdos file system:

```sh
mount -t msdos /dev/hdb1 /mnt
```

The disk is a temporary image file; the guest reads and writes it as any
other disk, and guest writes do not reach the host folder while the machine runs.
A background metadata scan checks for host changes every two seconds and
reports the first observed change on stderr. It does not update the mounted
image. Flush and shut down the guest before restarting to rebuild the disk.
This scan is advisory: same-size edits with unchanged timestamps may be missed.
**When the run ends** (the console closes, or the probe's budget is spent)
the files the guest created or changed are copied into the folder, and new
directories are made. Write-back still uses the original host paths for existing
files and lowercase 8.3 aliases for new files and directories.
Nothing in the folder is deleted or renamed: a file deleted on the disk
stays, a renamed one appears under its new name beside the old. A host file
that also changed on the host during the run is not overwritten; the run's
summary names it and keeps the temporary disk image for recovery. Linux keeps writes in its buffers, so run `sync` or
`umount /mnt` before closing the console. If the FAT volume cannot be read
back, nothing is copied and the image file is kept and named.

```powershell
pil --dos-console --boot images/mcc-1.0/nocdboot --floppy images/mcc-1.0/root --hd-image images/mcc-1.0/hd40.img --hd-folder share --rtc-year 1994
```
```sh
pil --dos-console --boot images/mcc-1.0/nocdboot --floppy images/mcc-1.0/root --hd-image images/mcc-1.0/hd40.img --hd-folder share --rtc-year 1994
```

With a fixed disk 81h the BIOS also has its parameter table at F000:E411
behind INT 46h (Linux's setup copies it too), CMOS 12h low nibble Fh and
1Ah = 47, two fixed disks at 0040:0075 and in INT 13h AH=08h, and the AT
controller answers as the primary slave.

The BIOS side: INT 13h 00h-04h, 08h, 15h-18h on drives 00h, 01h and 80h
(status at 0040:0041 and 0040:0074, the 64 KiB DMA limit on diskettes), the
diskette parameter table at F000:EFC7 behind INT 1Eh, CMOS register 10h with
the diskette types, the equipment word, INT 19h. With a fixed disk: its
parameter table at F000:E401 behind INT 41h (cylinders, heads, sectors, as
Linux's setup copies it), CMOS 12h = F0h and 19h = 47 (drive C: present,
user-defined type), one fixed disk at 0040:0075. XMS and upper memory belong
to Dine's DOS and are off; CPU exceptions and IRQ 8-15 vectors point at a
bare IRET, DOS vectors are 0000:0000.

Hardware an operating system drives itself, beyond the BIOS:
- **Diskette controller** (3F2h-3F7h, uPD765/82077 commands: specify,
  sense drive status, recalibrate, sense interrupt, seek, read/write data
  with multi-track, read ID, version) with **DMA channel 2** and **IRQ6**.
  Only a booted machine has it. Clearing bit 2 at 3F2h holds the controller
  in reset and discards unfinished commands and unread results. Setting it
  again releases reset. Writing bit 7 at 3F4h pulses software reset without
  changing drive selection or the DMA registers. Either reset supplies four
  Sense Interrupt Status replies. With bit 3 at 3F2h enabled, the master PIC
  latches IRQ6 even when masked or during CLI. A guest can poll its request
  register before enabling CPU interrupts. The secondary floppy ports
  372h-375h have no controller and read as FFh on a booted machine.
- **Hard-disk controller** (1F0h-1F7h, 3F6h; WD1003/ATA-1 task file:
  recalibrate, read and write sectors, verify, seek, diagnostics,
  initialize drive parameters, identify; CHS or LBA; software reset and
  nIEN) with **IRQ14** through the slave PIC, for fixed disk 80h as the
  primary master and 81h as its slave. Only a booted machine with a fixed
  disk has it; the other ATA channels, and the slave without a disk 81h,
  stay empty. The two drives share one task file, status and error
  register (commands complete at once, so neither is busy while the other
  is addressed).
- **Keyboard commands** through port 60h (ACK FAh, reset FAh AAh, echo,
  identify, FEh for unknown commands), for Dine's DOS too. Controller
  commands ADh/AEh turn the keyboard interface off and on: while it is
  off, keys wait in the keyboard (Linux 1.0's keyboard interrupt does so).
- **Diskette change line** (3F7h bit 7, INT 13h AH=16h), see above.
- **VGA registers** (src/dos_vga_regs.rs): the miscellaneous output,
  sequencer 0-4, CRTC 0-18h (11h bit 7 protects 0-7) and graphics
  controller 0-8 take any value. CPU access to A0000h follows the live
  sequencer and graphics controller (planes with map mask, read map, write
  modes, latches, chain-4; ordinary RAM with odd/even or the B0000h/B8000h
  maps), and the shown mode is read from the registers: 320x200x256
  chained is mode 13h, 16-colour planar 320x200, 640x200, 640x350 and
  640x480 are 0Dh, 0Eh, 10h and 12h, text has the CRTC's columns and rows.
  Other layouts (mode X, other sizes) are shown as nothing. Not modelled:
  odd/even graphics addressing, split screens, panning.
- **Serial port COM1** (`3F8h-3FFh`, 16450 UART with `IER`/`IIR`, loopback
  modem control/status, `OUT2` and **IRQ4**; optionally a Microsoft 2-button
  serial mouse with `--mouse`). A word access uses two consecutive registers
  within one UART, low byte first. Absent COM2–COM4 return `FFh` for a
  byte and `FFFFh` for a word. Writes to absent ports have no effect.
- **Unassigned ports** in a booted machine read as an open bus (`FFh`
  for a byte, `FFFFh` for a word). Byte reads also return `FFh` at addresses
  the Sound Blaster does not decode (220h-223h, 227h, 22Bh, 22Dh), where
  Linux 1.0's network drivers probe. Printer ports read 80h, so a printer probe still
  finds three ports (Linux: "lp0 exists").
- **Paging** with a TLB. Protected-mode code, paged or not, runs in the
  same compiled blocks as real-mode code; a block's code guard follows the
  page mapping.

See [PC validation](development/PC_VALIDATION.md) for guest checks.
Use the [PIL Launcher](../launcher/README.md): run
`launcher/PILlauncher.cmd` on Windows or `sh launcher/PILlauncher.sh`
on Linux, or start `python launcher/pil_launcher.py` with Tk installed.
Search with Ctrl+K and rescan with F5. The launcher discovers local media
and profiles; a detected config can still refer to missing media.
Review its selected disk and write mode before starting.

### Choose a fresh boot or a saved machine

**Fresh start** boots the configured media normally. It does not erase the
disk or restore an earlier disk image. **Resume** lists matching snapshots
by boot disk or snapshot name. **Snapshots** lists all saved machines from
the checkout root and the `images/` and `snapshots/` trees. Use **Browse**
for other locations. Only open trusted snapshots.

Review the disks before pressing **Resume**. PIL Launcher reads the
`PILSTAT1` header and uses the saved disk slots, RAM and network status.
If a folder is missing beside the snapshot, it checks the checkout for the
saved folder name. If the header omitted an external path, the matching
profile can supply the boot disk, D folder or CD. **Change** reconnects
an original hard disk, host folder or CD. The launcher remembers this
selection per snapshot path, slot and disk fingerprint in
`%LOCALAPPDATA%/PIL/media.sqlite` on Windows or
`~/.config/PIL/media.sqlite` elsewhere. File-backed floppies must remain
at their saved relative paths. Embedded floppies need no external file.

Review the selected write mode before resuming; volatile copy-on-write
changes need a new snapshot to survive closing the session. A persistent
overlay retains fixed-disk changes in its sidecar. Close any other machine
using a locked disk. If disk contents changed, prefer reconnecting original
media. A forced retry bypasses fingerprints and discards stale fixed-disk
overlay sectors; guest RAM may still contain stale filesystem caches.
Use the recovery actions for missing media without deleting the original
snapshot unless explicitly intended.

For an individual shortcut, `python tools/make_os_shortcuts.py --name Demo --image images/disk.img --boot-hd`
boots a fixed disk. Use `--hd-image images/disk.img` with an ISO as
`--image` to attach a companion disk instead.
