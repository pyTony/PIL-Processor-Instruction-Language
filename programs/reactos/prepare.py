"""Generate replacement framebuf sources in a new staging directory."""
import argparse
from pathlib import Path


def prepare(root, output):
    folder = root / "win32ss/drivers/displays/framebuf"
    edits = {
        "enable.c": [
            ('#include "framebuf.h"', '#include "framebuf.h"\n#include "dine_blt.h"'),
            ("{INDEX_DrvEnablePDEV,", "{INDEX_DrvBitBlt, (PFN)DineBitBlt},\n   {INDEX_DrvEnablePDEV,"),
        ],
        "surface.c": [
            ("EngAssociateSurface(hSurface, ppdev->hDevEng, 0)",
             "EngAssociateSurface(hSurface, ppdev->hDevEng, "
             "BitmapType == BMF_32BPP ? HOOK_BITBLT : 0)"),
        ],
    }
    staged = {}
    for name, changes in edits.items():
        data = (folder / name).read_text(encoding="utf-8")
        if "DineBitBlt" in data or "INDEX_DrvBitBlt" in data:
            raise ValueError(f"{name} already has a BitBlt hook")
        for old, new in changes:
            if data.count(old) != 1:
                raise ValueError(f"unexpected {name} layout, check ReactOS revision")
            data = data.replace(old, new)
        staged[name] = data
    staged["dine_blt.h"] = Path(__file__).with_name("dine_blt.h").read_text(encoding="utf-8")
    output.mkdir(parents=True, exist_ok=False)
    for name, data in staged.items():
        (output / name).write_text(data, encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    prepare(args.root, args.output)
