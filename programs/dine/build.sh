#!/bin/sh
# Run from the dev checkout root with GNU binutils for x86.
set -eu
dest=target/dine
mkdir -p "$dest"
as --32 programs/dine/probe.s -o "$dest/probe.o"
ld -melf_i386 --oformat binary -Ttext 0x100 "$dest/probe.o" -o "$dest/DINE.COM"
as --32 --defsym floppy=1 programs/dine/probe.s -o "$dest/boot.o"
ld -melf_i386 --oformat binary -Ttext 0x7c00 "$dest/boot.o" -o "$dest/probe.img"
truncate -s 1474560 "$dest/probe.img"
