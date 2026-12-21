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


def render_inf(size):
    width, height = SIZES[size]
    lines = [
        "; INF file for VMDisp9x VESA VBE 2.0 display driver on Windows 95",
        "[version]",
        'signature="$CHICAGO$"',
        "Class=DISPLAY",
        "Provider=%Mfg%",
        "",
        "[DestinationDirs]",
        "DefaultDestDir = 11",
        "Driver.Copy = 11",
        "",
        "[SourceDisksNames]",
        '1="VMDisp9x VESA Display Driver Disk",,0',
        "",
        "[SourceDisksFiles]",
        "vesamini.drv=1",
        "vesamini.vxd=1",
        "vmhal9x.dll=1",
        "vmdisp9x.dll=1",
        "vmhal486.dll=1",
        "",
        "[Manufacturer]",
        "%Mfg%=Mfg",
        "",
        "[Mfg]",
        "%DeviceDesc% = VGA, *PNP0900",
        "%DeviceDesc% = VGA, *PNP0917",
        "%DeviceDesc% = VGA, NOPNP",
        "%DeviceDescPCI% = PCIVID, PCI\\CC_0300",
        "",
        "[PCIVID]",
        "CopyFiles=Driver.Copy",
        "DelReg=Prev.DelReg",
        "AddReg=Driver.AddReg",
        "",
        "[VGA]",
        "CopyFiles=Driver.Copy",
        "DelReg=Prev.DelReg",
        "AddReg=Driver.AddReg",
        "LogConfig=VGA.LogConfig",
        "",
        "[VGA.LogConfig]",
        "ConfigPriority=HARDWIRED",
        "IOConfig=3B0-3BB",
        "IOConfig=3C0-3DF",
        "MemConfig=A0000-AFFFF",
        "MemConfig=B8000-BFFFF",
        "MemConfig=C0000-C7FFF",
        "",
        "[Driver.Copy]",
        "vesamini.drv",
        "vesamini.vxd",
        "vmhal9x.dll",
        "vmdisp9x.dll",
        "vmhal486.dll",
        "",
        "[Prev.DelReg]",
        "HKR,,Ver",
        "HKR,,DevLoader",
        "HKR,DEFAULT",
        "HKR,MODES",
        "HKR,CURRENT",
        "",
        "[Driver.AddReg]",
        "HKR,,Ver,,4.0",
        "HKR,,DevLoader,,*vdd",
        f'HKR,DEFAULT,Mode,,"8,{width},{height}"',
        "HKR,DEFAULT,drv,,vesamini.drv",
        'HKR,DEFAULT,vdd,,"*vdd,*vflatd"',
        "HKR,DEFAULT,minivdd,,vesamini.vxd",
        "HKR,DEFAULT,RefreshRate,,-1",
        "HKR,DEFAULT,DDC,,0",
        'HKR,"MODES\\4\\640,480",drv,,vga.drv',
        'HKR,"MODES\\4\\640,480",vdd,,*vdd',
        'HKR,"MODES\\8\\640,480"',
        'HKR,"MODES\\8\\800,600"',
        'HKR,"MODES\\8\\1024,768"',
        'HKR,"MODES\\8\\1280,1024"',
        'HKR,"MODES\\16\\640,480"',
        'HKR,"MODES\\16\\800,600"',
        'HKR,"MODES\\16\\1024,768"',
        'HKR,"MODES\\24\\640,480"',
        'HKR,"MODES\\24\\800,600"',
        'HKR,"MODES\\24\\1024,768"',
        'HKR,"MODES\\32\\640,480"',
        'HKR,"MODES\\32\\800,600"',
        'HKR,"MODES\\32\\1024,768"',
        "",
        "[Strings]",
        'Mfg="VMDisp9x"',
        'DeviceDesc="VESA VBE 2.0 Display Driver (VMDisp9x)"',
        'DeviceDescPCI="VESA VBE 2.0 PCI Display Driver (VMDisp9x)"',
        "",
    ]
    return "\r\n".join(lines).encode("ascii")


def prepare(archive, output, size):
    with archive.open("rb") as source:
        if hashlib.sha256(source.read()).hexdigest() != DIGEST:
            raise ValueError("expected the VMDisp9x 1.2025.0.119b 2D ZIP")
        with ZipFile(source) as bundle:
            files = {name: bundle.read(name) for name in FILES}
    files["vesamini.drv"] = desktop_size(files["vesamini.drv"], size)
    files["vesamini.inf"] = render_inf(size)
    output.mkdir(parents=True, exist_ok=False)
    for name, content in files.items():
        (output / name).write_bytes(content)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, nargs="?")
    parser.add_argument("output", type=Path, nargs="?", help="new directory on the guest transfer drive")
    parser.add_argument("--size", choices=SIZES, default="1024x768")
    parser.add_argument("--write-inf", type=Path, help="write only vesamini.inf to PATH")
    args = parser.parse_args()
    if args.write_inf is not None:
        if args.archive is not None or args.output is not None:
            parser.error("--write-inf cannot be combined with archive/output")
        args.write_inf.write_bytes(render_inf(args.size))
    else:
        if args.archive is None or args.output is None:
            parser.error("archive and output are required unless --write-inf is given")
        prepare(args.archive, args.output, args.size)
