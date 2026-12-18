# PIL 0.51.0-alpha.1

Development milestone, 18 December 2026

## Windowed MS-DOS Prompt in Windows 95 OSR2

The shared BIOS runs VGA mode, cursor and page changes through ROM code
so a virtual-8086 monitor can intercept the port writes. Blocking keyboard
reads wait in guest code. Text services check for guest page faults before
modifying video memory.

In a local boot test with the `686` CPU profile, a windowed MS-DOS Prompt
opened at startup. `echo test` printed `test`, `ver` reported 4.00.1111 and
`exit` returned to the desktop. This test did not cover full-screen DOS or
the 486DX profile.

## Runtime packaging

The debugger opens without a built-in program. Supply a path with
`pil --repl --load PATH`, or use `pil --debug-service --dos PROGRAM` for DOS.
Build scripts no longer generate sample binaries. Demos, benchmark drivers,
test commands and verification suites remain available in the development tree.

## Other changes since 0.50

- Booted folder disks expose VFAT long names alongside DOS short names.
- BIOS text output uses the active page geometry in extended text modes.
- Sound Blaster 16 emulation handles optional ASP probes and DMA starts
  while the channel is masked.
