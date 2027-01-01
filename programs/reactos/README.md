# Experimental ReactOS i386 framebuffer extension

This source kit targets the GCC build of ReactOS releases/0.4.16. It keeps
the existing VBEMP mode setup, mapping, teardown and cursor handling. It
registers a DrvBitBlt hook on 32-bit primary bitmaps. Unclipped solid
PATCOPY, BLACKNESS, WHITENESS and same-surface SRCCOPY can use forward
REP STOSD and MOVSD on each row. Downward copies visit rows in reverse.
Unsupported cases including rightward same-row overlap go to EngBitBlt.
This uses PIL's bulk instruction paths. It does not submit Dine MMIO commands.

## Build in a disposable ReactOS source checkout

Use an unmodified [ReactOS release tree](https://github.com/reactos/reactos/tree/releases/0.4.16/win32ss/drivers/displays/framebuf).
From the PIL checkout run the following with a new output directory.

    python programs/reactos/prepare.py ../reactos target/reactos-framebuf

Review the two generated C files against the originals. Copy enable.c,
surface.c and dine_blt.h from that staging directory into the disposable
tree's win32ss/drivers/displays/framebuf directory. Build the framebuf
target in a configured i386 GCC ReactOS build, then rebuild the test boot
media using the same tree. Keep the stock image for rollback. Do not mix
driver binaries between OS builds. The generator preserves upstream source
headers. Generated ReactOS sources and binaries are outside this repository.
The extension header is GPL-2.0-or-later.

## Verification

Run python -m unittest discover -s tests/ci -p test_reactos_blt.py on
x86-64 Linux. The harness compiles an i386 object and exercises the same
header with mock DDI types on the host. This does not verify kernel ABI,
surface dispatch or desktop performance. Compare stock and modified images
at the same 32-bit mode on disposable disks. Check cursor trails, scrolling,
overlapping window moves, clipped repaints and mode changes. Measure launch
and redraw separately. A full ReactOS build and guest testing are pending.
