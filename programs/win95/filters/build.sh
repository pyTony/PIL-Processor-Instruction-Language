#!/bin/sh
# Run from the repository root with GNU binutils for x86 and i386pe.
set -eu
mkdir -p target/filters
for name in UPPER ROT13; do
    upper=0
    if [ "$name" = UPPER ]; then upper=1; fi
    base=target/filters/$name
    as --32 --defsym upper=$upper programs/win95/filters/filter.s -o "$base.o"
    ld -mi386pe --image-base 0x400000 --disable-reloc-section --disable-dynamicbase \
        --subsystem console:4.0 --major-os-version 4 --minor-os-version 0 \
        --no-insert-timestamp -s -e _start "$base.o" -o "$base.EXE"
done
