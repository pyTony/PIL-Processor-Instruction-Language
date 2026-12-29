# Original Windows 95/98 `DINE.DRV` display driver kit

This directory provides a pure-Python, reproducible builder for an original
16-bit NE Windows 95/98 `DIBENG.DLL` minidriver (`dine.drv` + `dine.inf`) with
no third-party binaries or external assemblers.

- **Stage 2a (`--passthrough`):** Minimal pass-through baseline over the VBE
  linear framebuffer that initializes `GDIINFO`, `DIBENGINE`, palette and
  cursor wrappers, and forwards all GDI drawing entry points directly to
  `DIBENG.DLL`.
- **Stage 2d (default):** Sets the VBE linear framebuffer mode, maps the LFB
  via DPMI (`INT 31h` `0800h`/`0000h`/`0007h`/`0008h`/`0009h`), handles
  temporary `CreateIC` (`wStyle & 0x8000`) and primary `Disable` checks cleanly,
  and probes the synthetic PCI VGA (`FFFE:5049`) Dine ABI 1.3 capability
  (`E1000000h` 4 KiB MMIO command aperture) via DPMI `INT 31h AX=0300h`
  (`BL=1Ah`). Accelerates VRAM solid fills (`BLACKNESS`, `WHITENESS`) and
  VRAM-to-VRAM `SRCCOPY` `BitBlt` calls with `DIB_BeginAccess`/`DIB_EndAccess`
  (`FB_ACCESS_CURSOR = 0x0008`), falling back immediately to `DIB_BitBlt` for
  every other operation.

`dine.inf` sets `DriverVer=12/29/2026,1.3.0.0` and advertises both legacy
PNP display IDs and the synthetic PCI VESA/VBE adapter IDs
(`PCI\VEN_FFFE&DEV_5049` and `PCI\CC_0300`).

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

## Live Windows 95 verification (disposable copy / `--cow`)

Verified headlessly on disposable copies of a Windows 95 image via
`pil --boot-probe ... --hd --cpu 686 --ram 64` (logged boot,
`BOOTLOG.TXT`):

- `LoadSuccess = vesamini.drv`, `LoadSuccess = DIBENG.DLL`,
  `InitDone = DISPLAY`, `InitDone = Display Resources`, `LoadSuccess = user.exe`,
  `InitDone = Final USER`, and `InitDone = TSRQuery` with zero display load
  failures.
- `1024x768, mode 6fh` (VBE linear framebuffer) rendered cleanly for:
  - accelerated `1024x768x8` (including modal dialog redraw and cursor
    exclusion after keyboard input),
  - pass-through `1024x768x8`, and
  - accelerated `1024x768x16` (`BI_BITFIELDS` RGB565).

> **Note:** MMIO doorbell hit counts were not separately instrumented in the
> headless Windows 95 boot-probe runs above; interactive desktop/application
> testing and Windows 98 display installation should still be performed on a
> disposable `--cow` disk image.

## Test safely on a disposable `--cow` Windows 95/98 disk

1. Boot Windows 95/98 with `--cow` and `--hd-folder driveD`.
2. In **Device Manager -> Display adapters -> Properties -> Update Driver**,
   point Windows to `D:\dine_drv\dine.inf` (or `D:\dine_drv_base\dine.inf`
   for the pass-through baseline).
3. Record idle, scrolling, and window-drag runs with the console monitor CSV
   logger and compare against the VGA baseline.
4. Close the window without saving to roll back instantly (because `--cow`
   discards disk writes).
