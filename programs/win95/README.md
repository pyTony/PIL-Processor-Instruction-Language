# Windows 95 indexed desktop

This is a fixed startup profile for testing 256 colours on a **copy** of an
installed Windows 95 OSR2 disk. Retain the original for other depths.
The tested JW Soft `VBEMP.DRV` build (`19.12.0001`) accepted 16, 24 and 32
bits at startup and changed an 8-bit request to 16 inside its own `GetConfig`
routine (forcing any depth other than 16, 24 or 32 to `0x10`). Editing the
list of available modes in the INF or registry alone left that behaviour
intact.

## Prepare the guest files

Download the [VMDisp9x 2D ZIP from release v1.2025.0.119](https://github.com/JHRobotics/vmdisp9x/releases/download/v1.2025.0.119/vmdisp9x-1.2025.0.119b-driver-2d.zip)
to the ignored images directory. Run from the checkout root with Python 3.

    python programs/win95/prepare_vesa.py images/vmdisp9x-1.2025.0.119b-driver-2d.zip drive95/WIN95/PIL256

The script checks the release digest and creates a new directory containing
the driver binaries, licence and a generated `vesamini.inf` listing the exact
VBE 2.0 modes exposed by PIL (`640x480`, `800x600`, `1024x768` at 8/16/24/32
bpp, plus `1280x1024` at 8 bpp). It sets the initial width and height in the
driver's NE data segment to 1024x768 and leaves the instructions, 8-bit
default, DPI and other binaries intact. Use `--size 640x480` for the upstream
defaults, or `--write-inf PATH` to generate only `vesamini.inf` for an
existing extracted kit. See the [driver initialization source](https://github.com/JHRobotics/vmdisp9x/blob/v1.2025.0.119/init.c).
Keep the archive and generated files local.

## Install on the guest copy

Use the updated PIL build. In a separate boot profile select the copied
disk and the transfer folder. The following steps assume Windows is in
`C:\WINDOWS` and the transfer folder appears as D in the guest.

1. Open **Control Panel → Display → Settings → Change Display Type**.
2. Next to **Adapter Type**, click **Change → Have Disk** and browse to
   `D:\WIN95\PIL256` (which contains `vesamini.inf` and the driver files).
3. Select **VESA VBE 2.0 Display Driver (VMDisp9x)** and complete the wizard.
   Windows 95 copies the DRV, VXD and DLL files to `C:\WINDOWS\SYSTEM` and
   registers `DEFAULT\drv`, `DEFAULT\minivdd` and `MODES\8|16|24|32\*` so
   **Display Properties** and `ChangeDisplaySettings` know the supported modes.
4. Restart the guest copy. A persistent install needs writable media; use the
   original disk to revert.

If you only need a fixed startup mode without live mode switching, you can
still copy the files to `C:\WINDOWS\SYSTEM`, set `minivdd=vesamini.vxd` under
the active display adapter's `DEFAULT` registry key, and set
`display.drv=vesamini.drv` under `[boot]` in `SYSTEM.INI`.

The VESA driver probed the physical framebuffer before its first graphics mode
set. A Windows probe read 1024x768, BITSPIXEL 8 and SIZEPALETTE 256 through
GetDeviceCaps. The same test with the unmodified driver defaults read 640x480
and 256 entries. A separate boot reached the 1024x768 desktop. Without the
INF-registered `MODES` keys, a live `ChangeDisplaySettings` request returned
`DISP_CHANGE_BADMODE`.

## Coverage

| Environment | Check |
| --- | --- |
| Direct DOS | VGATEST /V mode 100h final frame, labels and blank background covered by regression tests |
| Windowed DOS under Windows | Check palette and switching focus |
| Full-screen DOS under Windows | Use the PIF Screen setting, run graphics, exit and check desktop restoration |
| Win16 | Check palette realization and switching between applications |
| Win32 | Desktop depth and palette size measured locally; verify live 8/16/24/32-bit Display Properties switching after installing with `vesamini.inf` |
