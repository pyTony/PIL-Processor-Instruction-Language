# Windows 95 indexed desktop

This is a fixed startup profile for testing 256 colours on a **copy** of an
installed Windows 95 OSR2 disk. Retain the original for other depths.
The tested VBEMP build accepted 16, 24 and 32 bits at startup and changed
an 8-bit request to 16. Editing the list of available modes alone left
that behaviour intact.

## Prepare the guest files

Download the [VMDisp9x 2D ZIP from release v1.2025.0.119](https://github.com/JHRobotics/vmdisp9x/releases/download/v1.2025.0.119/vmdisp9x-1.2025.0.119b-driver-2d.zip)
to the ignored images directory. Run from the checkout root with Python 3.

    python programs/win95/prepare_vesa.py images/vmdisp9x-1.2025.0.119b-driver-2d.zip drive95/WIN95/PIL256

The script checks the release digest and creates a new directory. It sets
the initial width and height in the driver's NE data segment to 1024x768.
It leaves the instructions, 8-bit default, DPI and other binaries intact.
Use `--size 640x480` for the upstream defaults. The original MIT licence
travels with the kit. See the [driver initialization source](https://github.com/JHRobotics/vmdisp9x/blob/v1.2025.0.119/init.c).
Keep the archive and generated files local.

## Install on the guest copy

Use the updated PIL build. In a separate boot profile select the copied
disk and the transfer folder. The following steps assume Windows is in
`C:\WINDOWS` and the transfer folder appears as D in the guest.

1. Copy the DRV, VXD and three DLLs from `D:\WIN95\PIL256` to
   `C:\WINDOWS\SYSTEM` in the guest. Keep the licence with the guest.
2. In the **guest** registry locate the active adapter under
   `HKEY_LOCAL_MACHINE\System\CurrentControlSet\Services\Class\Display`.
   Confirm the subkey by its driver description. The test image used
   `0000`. Under that adapter's `DEFAULT` key set the string `minivdd`
   to `vesamini.vxd`. Leave the other values intact.
3. In the guest's `SYSTEM.INI`, change the existing `display.drv` entry
   in `[boot]` to `display.drv=vesamini.drv`. This directly selects the
   16-bit display driver. Keep the existing `[386Enh]` display entry.
4. Shut down and boot the copy. A persistent install needs writable
   media. Use the original disk to revert.

The local test used the guest registry editor in DOS before starting
Windows. The VESA driver probed the physical framebuffer before its first
graphics mode set. A Windows probe read 1024x768, BITSPIXEL 8 and
SIZEPALETTE 256 through GetDeviceCaps. The same test with the unmodified
driver defaults read 640x480 and 256 entries. A separate boot reached
the 1024x768 desktop. A live ChangeDisplaySettings request returned
DISP_CHANGE_BADMODE. Changing modes in Display Properties is still open.

## Coverage

| Environment | Check |
| --- | --- |
| Direct DOS | VGATEST /V mode 100h final frame, labels and blank background covered by regression tests |
| Windowed DOS under Windows | Check palette and switching focus |
| Full-screen DOS under Windows | Use the PIF Screen setting, run graphics, exit and check desktop restoration |
| Win16 | Check palette realization and switching between applications |
| Win32 | Desktop depth and palette size measured locally. Check application palette changes separately |
