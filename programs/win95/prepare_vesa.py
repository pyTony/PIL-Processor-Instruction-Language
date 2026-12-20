"""Prepare a local Windows 95 indexed VESA driver kit from a pinned 2D release."""
import argparse
import hashlib
from pathlib import Path
import struct
from zipfile import ZipFile

DIGEST = "e0d698a6089347a6a619ed439c092f247392fbafac6b342f4651c1380911fb23"
FILES = ("vesamini.drv", "vesamini.vxd", "vmhal9x.dll", "vmdisp9x.dll",
         "vmhal486.dll", "license.txt", "version.txt")
SIZES = {"640x480": (640, 480), "800x600": (800, 600), "1024x768": (1024, 768)}


def desktop_size(driver, size):
    # VMDisp9x init.c initializes wScrX, wScrY, wDpi and wBpp in the
    # automatic data segment. Only the two dimensions are configurable here.
    ne, = struct.unpack_from("<I", driver, 0x3c)
    auto, = struct.unpack_from("<H", driver, ne + 14)
    table, = struct.unpack_from("<H", driver, ne + 34)
    shift, = struct.unpack_from("<H", driver, ne + 50)
    sector, length, flags = struct.unpack_from("<HHH", driver, ne + table + 8 * (auto - 1))
    start = sector << shift
    data = driver[start:start + length]
    defaults = struct.pack("<4H", 640, 480, 96, 8)
    if driver[ne:ne + 2] != b"NE" or not flags & 1 or data.count(defaults) != 1:
        raise ValueError("unexpected driver data layout")
    pos = start + data.index(defaults)
    return driver[:pos] + struct.pack("<HH", *SIZES[size]) + driver[pos + 4:]


def prepare(archive, output, size):
    with archive.open("rb") as source:
        if hashlib.sha256(source.read()).hexdigest() != DIGEST:
            raise ValueError("expected the VMDisp9x 1.2025.0.119b 2D ZIP")
        with ZipFile(source) as bundle:
            files = {name: bundle.read(name) for name in FILES}
    files["vesamini.drv"] = desktop_size(files["vesamini.drv"], size)
    output.mkdir(parents=True, exist_ok=False)
    for name, content in files.items():
        (output / name).write_bytes(content)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("output", type=Path, help="new directory on the guest transfer drive")
    parser.add_argument("--size", choices=SIZES, default="1024x768")
    args = parser.parse_args()
    prepare(args.archive, args.output, args.size)
