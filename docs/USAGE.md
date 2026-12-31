# PIL usage and quickstart

Use the [runtime usage reference](../delivery/source/USAGE.md) for the
supported CLI, the [PIL Launcher](../launcher/README.md) for choosing guests
and media, and `pil --help` for the version you have built. Full developer
commands and tests belong to dev; the exported main runtime has a smaller
set of commands.

## Build and start

From the checkout root:

```powershell
cargo build --release --locked
.\target\release\pil.exe --help
.\target\release\pil.exe --launcher
.\target\release\pil.exe --pildos
```

On Linux/Termux use `./target/release/pil`. For X11 desktop windows build
with `--features x11`. See [DOS console options](DOS_CONSOLE.md) for
native keyboard, mouse, display and terminal behavior.

## Run DOS programs or a shell

Examples use the development checkout's guest examples and locally
provided DOS media. Paths are relative to the checkout; substitute
your own files where needed.

```powershell
pil --dos-console --window --mount driveD images/FD14LITE.img::COMMAND.COM
pil --dos-console --window programs/dos/MANDVGA.COM
pil --dos-text programs/dos/FACTOR.COM
```

Use [DOS environment configuration](DOS_CONFIG.md) for drive mappings,
startup arguments, time, country, mouse, FPU and display settings.
For an optional Python/Tk terminal or COM1 bridge, see
[DOS console](DOS_CONSOLE.md) and [native graphics bridge](PILDOS_RUST_GRAPHICS.md).
The native console needs no Python.

## Run other guest types

[Booting PC images](BOOT.md) explains bootable floppies, installed hard
disks, CD-ROM, disk write modes and snapshots. See
[native applications](NATIVE_APPLICATIONS.md) for supported direct ELF32,
PE32 and compiled guest execution, [CP/M](Z80_CPM.md) for Z80/Z180, and
[Dine Display](DINE_DISPLAY.md) for a separate Android/Windows viewer.

## Develop and verify

- [Debugger and REPL](DEBUGGER.md)
- [Development-only DOS/BIOS probes](DOS_PROBE.md)
- [CI and test selection](development/CI.md)
- [Native application and benchmark checks](development/NATIVE_APPLICATION_CHECKS.md)
- [Development tools](../tools/README.md)

From dev, a basic source-level verification run is:

```powershell
cargo test --locked
```

Select the appropriate tests for a particular feature and record the
tested source revision, configuration and observed result. A successful
probe, boot or automated test alone does not establish full guest support.
