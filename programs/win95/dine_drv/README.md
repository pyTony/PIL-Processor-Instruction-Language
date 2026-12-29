# Original Windows 95 `DINE.DRV` display driver kit

This directory provides a pure-Python, reproducible builder for an original
16-bit NE Windows 95 `DIBENG.DLL` minidriver (`dine.drv` + `dine.inf`) with
no third-party binaries or external assemblers.

- **Stage 2a (`--passthrough`):** Minimal pass-through baseline over the VBE
  linear framebuffer that forwards all GDI entry points directly to
  `DIBENG.DLL`.
- **Stage 2b/2c (default):** Enables the VBE mode and probes the synthetic
  PCI VGA (`FFFE:5049`) Dine ABI 1.3 capability (`E1000000h` 4 KiB MMIO
  command aperture), accelerating VRAM solid fills (`BLACKNESS`, `WHITENESS`)
  and VRAM-to-VRAM `SRCCOPY` `BitBlt` calls with immediate fallback to
  `DIB_BitBlt` for every other operation.

## Build the driver kit

```powershell
python programs/win95/dine_drv/build_dine_drv.py --output-dir driveD/dine_drv --size 1024x768 --bpp 8
# Stage 2a pass-through baseline:
python programs/win95/dine_drv/build_dine_drv.py --output-dir driveD/dine_drv_base --size 1024x768 --bpp 8 --passthrough
```

Validate any generated NE binary structurally:

```powershell
python programs/win95/dine_drv/build_dine_drv.py --check-ne driveD/dine_drv/dine.drv
```

## Test safely on a disposable `--cow` Windows 95 disk

1. Boot Windows 95 with `--cow` and `--hd-folder driveD`.
2. In **Device Manager -> Display adapters -> Properties -> Update Driver**,
   point Windows 95 to `D:\dine_drv\dine.inf` (or `D:\dine_drv_base\dine.inf`
   for the pass-through baseline).
3. Record idle, scrolling, and window-drag runs with the console monitor CSV
   logger and compare against the VMDisp9x/VGA baseline.
4. Close the window without saving to roll back instantly (because `--cow`
   discards disk writes).

> **Note:** Automated CI verifies the NE structure, export ordinals, import
> relocations, and `DINE.INF` syntax on both Windows and Linux. Live desktop
> validation inside Windows 95 must be performed on a disposable `--cow` disk
> image; the current prototype does not claim full Windows 95 desktop bring-up
> yet (e.g. DPMI selector mapping for `E1000000h` and `GDIINFO` customization
> will be refined during live Win95 testing).
