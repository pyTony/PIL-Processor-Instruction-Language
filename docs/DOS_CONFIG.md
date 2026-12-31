# DOS environment configuration

For ordered floppy sets and the Rust window's **Ctrl+Shift+M** host drive
menu, see [multi-disk installation media](DOS_INSTALL_MEDIA.md).

The Python-free Rust route is `pil --dos-text` (Windows:
`.\target\release\pil.exe --dos-text`), or `tools/PILdos.vbs --rust-text` /
`sh tools/PILdos.sh --rust-text`. It reads the same startup and drive configuration.
See [Rust DOS console](DOS_CONSOLE.md) for options and redirected I/O behavior.

## Native profile launcher

Run `pil --launcher` to browse guest profiles in the folder containing
the selected PILdos configuration. Pass a directory to browse another
folder. Use `--tty` for a terminal or `--window` for a graphical build.

Choose a profile with the arrow keys and press Enter to start, or double-click
its name in the window. The preview shows the launch target, CPU speed,
keyboard, networking and disk write policy. A writable guest can change its
disk image. Enable **Discard writes** for a disposable boot session.

| Key | Action |
| --- | --- |
| N | Name a new profile and choose a DOS program, boot disk or saved machine |
| F2 | Edit the selected profile |
| F6 | Edit shared preferences in `pil.conf` or the file selected by `PIL_CONFIG` |
| F5 | Refresh the list of .conf files |
| Esc | Return or quit |

In the editor, press F2 to save or F10 to save and close. A value marked
**(shared)** is inherited. Delete a profile override to inherit it again.
Use `pil --pildos --shared [CONFIG]` to edit the shared settings directly.
Existing shortcuts and direct command-line launches still work.

## Shared host preferences

An optional `pil.conf` beside the selected profile supplies defaults. With
no profile selected, PIL looks in the working directory. Set `PIL_CONFIG`
to use a specific shared file. Profile settings override shared preferences
and command-line options have highest priority. A file explicitly selected
as the guest profile is read once as a profile.

Shared files accept only `guest_keymap`, `country`, `utc_offset`,
`host_pointer`, `speaker_volume`, `mouse`, `ansi`, `forms_model` and
`mhz`. Keep media, network and program settings in the guest profile.

In the graphical console for a booted PC, Ctrl+Shift+M opens the menu.
Choose US, UK or Finnish under Clipboard to match the guest keyboard
layout for pasted text. This selection lasts for the session.

## Separate disk boot profiles

Start the supplied Windows 95 profile `win95.conf` from the project directory.

```powershell
.\target\release\pil.exe --dos-console --window --config .\win95.conf
```

This leaves `pildos.conf` and the DOS startup command alone. The profile
boots the writable `images/win95-install-ready.img` and attaches
`images/Win95 OSR2.ISO` read-only. Comment out `cdrom=` if the ISO is
unavailable. The supplied profile enables mouse input; the booted
guest uses the active PS/2 path or COM1 serial mouse. Review the profile
for CPU, speed, host cursor and paste layout settings.
RAM and the RTC retain the emulator defaults.

If `drive95` exists it becomes a second hard disk. Use it for existing DOS
programs. New and changed files copy back on exit. The CD drive letter
may change when a second disk is present. The guest controls drive letters.
The `E=` DOS mapping has no effect during Windows boot. To attach a disk
image in place of the shared folder, pass `--hd-image` with a writable copy.
The profile does not execute the shared AUTOEXEC.BAT or replace COMMAND.COM.
If installed, 4DOS can be started manually in a DOS window.

For another guest, copy the file and adjust the paths relative to its
directory. The Rust console reads `boot_hd` and `cdrom` only from an explicit
`--config`. An explicit program or `--boot` bypasses both media defaults.
`--boot-hd` and `--cdrom` override the corresponding paths. Use `boot_hd`
without `program` or `args`. Use `guest_keymap=us`, `uk` or `fi` to match
the keyboard layout installed in the guest.

### Windows 95 boots but My Computer has no CD drive

`cdrom=` attaches the ISO to the [secondary IDE master](https://github.com/pyTony/PIL-Processor-Instruction-Language/blob/dev/docs/BOOT.md#booting-a-cd-with-two-fixed-disks)
at port `170h` on IRQ 15. Windows may detect only the primary controller.
In that case a real-mode ATAPI driver and MSCDEX can provide a drive letter.

1. Close PIL. Copy the installed disk image and point `boot_hd=` in a copy
   of `win95.conf` at the working image. Keep the original image as a backup.
2. Obtain an ATAPI driver from your own media. The Oak driver used here was
   `CD1.SYS` on the installation CD's boot floppy image. Driver names and
   options vary. To transfer it via the supplied profile, put the file in
   the host's `drive95` folder before booting, then run
   `COPY D:\CD1.SYS C:\CD1.SYS` in the guest if the shared disk is D:.
3. Check that `C:\WINDOWS\COMMAND\MSCDEX.EXE` exists and R: is free.
   Edit the startup files on the guest's C: drive, preserving other entries.
   Update existing driver, `LASTDRIVE` or MSCDEX lines instead of duplicating
   them. Use the same device name in both files.

In `C:\CONFIG.SYS` use

```dos
DEVICE=C:\CD1.SYS /D:MSCD001
LASTDRIVE=Z
```

In `C:\AUTOEXEC.BAT` add this before any command that starts Windows.

```dos
C:\WINDOWS\COMMAND\MSCDEX.EXE /D:MSCD001 /L:R
```

Restart with the ISO attached. The Oak driver should report the secondary
master and MSCDEX should assign R:. Once the desktop appears, run
`DIR R:\` in an MS-DOS Prompt and check the volume label and directory.
If the driver finds no device, check the active profile and ISO path.
If the driver succeeds but MSCDEX fails, check the executable path,
matching `/D:` names and drive letter availability.

## Saving a booted PC

In the graphical console, open the menu with Ctrl+Shift+M to quick-save or
quick-load a booted machine. The default file uses the boot image name with
a `.pilstate` extension. Windows also offers file pickers for saving and
loading. To resume from the command line, run

```text
pil --dos-console --load-state images/system.pilstate
```

An explicit `--config` profile can use `load_state=images/system.pilstate`.
Omit program, arguments, CPU, FPU and RAM settings. The snapshot restores
the booted PC, including processor, memory and device state. It does not
support individual DOS application sessions. Use trusted snapshots from
the same build only. PILSTAT1 files contain guest RAM and may include secrets.

Saving does **not** undo writes to backing images. The snapshot includes
in-memory floppies and copy-on-write changes. Keep the original backing
media unchanged. Resume can locate images under the snapshot directory.
Automatically located fixed disks use copy-on-write, so save again to retain
changes. Use `--boot-hd` for the first fixed image, `--hd-image` for the
second and `--cdrom` for an external CD image. Explicit fixed images can be
writable. Add `--cow` for disposable writes. Supply the original
`--hd-folder` explicitly for a folder-backed disk.

Media checks sample the image and cannot detect every change. Only use
`--force-load-state` to bypass a known fingerprint mismatch. Size checks
still apply; when a backing fixed disk has changed, `--force-load-state`
clears any stale snapshot copy-on-write overlay sectors instead of
applying them over the modified image.

Folder-backed disks (`--hd-folder`) are rebuilt to match the snapshot's
saved cylinder count on resume and automatically refresh when host folder
files change (clearing stale snapshot overlay sectors; guest caches such
as Windows VCACHE may still require a guest reboot or refresh if files
were already cached). Removable `--floppy` images can also be passed with
`--load-state` to insert or swap drive `A:` with hardware media-change
signalling. Host network access requires `--net` or an enabled network
setting in the current configuration. Live host connections do not resume.

## Disposable hard disk sessions

Run this command twice for two independent sessions using one base image.

```powershell
.\target\release\pil.exe --dos-console --window --config win95.conf --cow
```

Alternatively put `cow=true` in an explicit console boot profile. Use
`--dos-console` for this option. Normal launches retain persistent writes
by default. Close existing writers before starting either session.

* Each launch opens fixed images read-only with shared locks. Ordinary
  writable fixed disk opens need an exclusive lock. Keep other tools and
  older PIL builds from modifying the base while in use.
* With `--cow`, changed sectors occupy RAM. Guest reads see them. Closing
  without saving a machine snapshot discards them, including installs
  and updates; the base image is never changed. Save a snapshot if the
  volatile session must be resumed.
* A folder-backed disk starts with a private FAT snapshot. Changes stay
  private and the temporary disk is removed without copy-back. The host
  folder restart menu is unavailable to prevent loss of the overlay.
* Writable floppy images, logs and other host files remain outside this
  isolation. Use separate files for each instance.

For a persistent writable overlay without changing the base image, use
`--cow-persist` or `cow_persist=true` in an explicit profile. It writes
changed fixed-disk sectors to a validated sibling `.pilcow` journal, so
changes survive a clean shutdown and cold boot. Do not mix it with
volatile `--cow`, move a sidecar to an unrelated image, or run two writers
against the same journal. Use the [boot guide](BOOT.md) for media handling
and keep backups before disk tests.

For immediate host file access in direct PILdos, mount a host directory.
FAT images imported as DOS file trees remain read-only. A booted OS owns
its FAT filesystem and may cache directories, so editing its underlying
sectors from the host while mounted can corrupt it. Use a network share
with a configured guest network for live exchange, or use ordinary
folder copy-back after closing a persistent session.

## Sharing D with a booted guest

With one fixed disk, pass `--config` explicitly to attach the configuration's
`D=` folder as a second FAT16 disk. Its path is relative to the config file.

```powershell
pil --dos-console --window --config pildos.conf --boot images/setup.iso --hd-image images/system.img
```

For later boots from the installed disk, keep the same configuration and
attach the ISO with `--cdrom`. The CD does not use either fixed disk slot.

```powershell
pil --dos-console --window --config pildos.conf --boot-hd images/system.img --cdrom images/setup.iso
```

For a repeatable machine profile, put `cpu=686` in a separate file such as
`pc686.conf`. Add `ram=64` only if you intend to use 64 MiB. Keep the same
RAM size as the original run when comparing boot paths. A machine profile
can omit `program` when you give the boot image on the command line.

```powershell
pil --dos-console --window --config pc686.conf --boot-hd images/system.img
```

Use `--rtc-year` and `--guest-keymap` on the command line if needed. The
interrupt controllers use the same hardware model for every guest.

If the installed disk fails to boot, close PIL and run
`pil-files --check-hd images/system.img` for a read-only report. A boot sector
that immediately calls INT 18h signals boot failure. Adding a CD with
`--cdrom` still starts the guest from the hard disk. To start from the
installation CD, use the first command above on a backup copy.

The guest assigns drive letters. With a formatted primary partition on the
first disk, DOS normally assigns C to that partition and D to the folder.
The CD appears as a read-only secondary IDE master, accessible
through a guest ATAPI driver. The DOS startup program, arguments and other
DOS drive mappings do not run inside a booted system.

`--hd-folder DIR` overrides the D folder. Automatic configuration discovery
alone does not enable sharing. The same explicit configuration works with
`--boot-probe` for CPU, FPU, RAM and D. Command-line options take precedence.

**Save your work before changing disks.** In the window, use Ctrl+Shift+M
or Shift+right-click to mount or unmount the second folder disk and restart
the guest. On restart or exit, new and changed files on that disk are copied
back to the host folder. Host files are never deleted by this operation.

## Build once, start without parameters

From the repository directory:

```powershell
cargo build --release --locked
Copy-Item pildos.conf.example pildos.conf
```

On Linux or Termux, use `cp pildos.conf.example pildos.conf`. Edit the paths
before starting. The example requires your local FreeDOS image, `driveD` folder
and `D:\AUTOEXEC.BAT`; the config file does not supply these files.

`tools/PILdos.vbs` on Windows and `sh tools/PILdos.sh` on Linux/Termux open the Rust
PILdos start page below (`pil --pildos`): Enter starts the configured
program, S opens the setup screen. The
older Python/Tk terminal is `python tools/dos_terminal.py`, or
`tools/PILdos.vbs --python` / `sh tools/PILdos.sh --python` (Linux/Termux needs a
graphical display for it). `tools/freedos.cmd` also uses the Python terminal and
connects COM1 to its launching console. For a headless terminal, run
`python tools/dos_terminal.py --headless --shell` for a command shell such as
COMMAND.COM (it starts with `/K CTTY COM1` and keeps running after Esc), or
`--headless` alone for any other program (Esc ends the run). The terminal
never guesses this from the program's name.

After Enter or F10, PILdos shows **Starting DOS...** while it loads the program
and drives. Image-backed programs use the bytes already read for the mounted
image. On Windows, setting `DINE_VIDEO_LOG` to a log filename also records the
program-and-drive loading time, which helps distinguish loading delays from
the DOS program's own startup.

When the desktop shortcut needs to rebuild the shared runtime, an **Updating
PIL DOS** progress console remains visible until the build finishes. Keep it
open; the PILdos start window opens after the update succeeds.

The `tools/PILdos.vbs` and `tools/PILdos.sh` desktop launchers prefer `target/release/pil`,
then `target/debug/pil`, and only use a root-level `pil` as a fallback (`.exe`
on Windows). Thus a stale root executable cannot shadow a newly built Cargo
release. `PILDOS_ENGINE` overrides this order when set. The Python debugger
and Python/Tk terminal use the most recently modified standard build, or an
explicit `--engine PATH`. Restart a running session to use a rebuilt engine.

## Setup screen: `pil --pildos`

`pil --pildos` edits the configuration on a setup screen and starts its
program. It is Rust only (no Python or Tk): the Dine window on Windows, the
terminal on Linux and Termux (`--tty` chooses the terminal on Windows too).

```powershell
.\target\release\pil.exe --pildos                 # .\pildos.conf, or PILDOS_CONFIG
.\target\release\pil.exe --pildos profiles\home.conf
.\target\release\pil.exe --pildos --tty
```

```sh
target/release/pil --pildos
target/release/pil --pildos profiles/home.conf
```

The file is chosen as for the frontend (CONFIG, then `PILDOS_CONFIG`, then
`pildos.conf`). When it does not exist yet, the screen starts from
`pildos.conf.example` in the same folder, and F2 writes the new file.

When the file exists, is valid and names a `program`, a start page comes
first. It shows the program, its command line and the drives, and the
result of the last run.

| Key on the start page | Effect |
| --- | --- |
| Enter (or F10) | Start the program; a key after it ends returns to the start page |
| S, F2 or Tab | Open the setup screen |
| Esc | Quit |

Without a file or a program the setup screen opens directly.

| Key | Effect |
| --- | --- |
| Up, Down, Tab | Select a setting |
| Enter, or typing | Edit a text setting; Enter accepts, Esc cancels |
| Enter, Space, Left, Right | Change a choice (country, fpu, host_pointer, own_programs, forms_model) or turn a switch on or off |
| Del | Remove the setting (its default applies) |
| F2 | Save |
| F10 | Save and start the program; a key after it ends returns to the start page (or this screen, when there is none) |
| Esc | Back to the start page, or quit when there is none (twice when there are unsaved changes; the second Esc drops them) |

In the windowed setup editor, Ctrl+C (or Ctrl+Shift+C) copies the complete
selected text field and Ctrl+V (or Ctrl+Shift+V / Shift+Insert) pastes host
clipboard text. Paste on a selected field replaces its value; paste while
editing inserts at the caret. Quoted paths copied from Explorer are unquoted.
Enter accepts the edit, Esc cancels it, and F2 saves the configuration.
On Windows, F3 opens a native file picker for program, drive and engine paths;
F4 opens a folder picker for drive A-E. Selecting a path prepares an edit
without mounting media or saving the configuration. Paths can also be typed
on every platform. The host clipboard shortcuts require a window backend.

Saving keeps the file as written: comments, blank lines, the order of the
settings, how each key is spelled (`D:`, `#@program=`, `utc-offset`), the
spacing around `=`, the line ends and a leading BOM. A changed value
rewrites only its own line, a new setting goes at the end, and a removed
one loses its line. The text is checked by the same parser as every other
command before it is written; a value the parser would refuse (an offset
outside -12:00..+14:00, a volume above 100, non-ASCII DOS arguments) is
refused while editing. Settings marked `*` are read only by the Python
terminal; the screen keeps and edits them, but `pil --dos-console` does not
use them.

F10 runs the program in the same window or terminal as `pil --dos-console`
does, with the configuration's drives, country, fpu, mouse, ansi,
utc_offset and host_pointer. Ctrl+] ends the program and returns to the screen.

`pil --dos-console` without PROGRAM also starts the configured program and
args, and with or without it takes fpu, mouse, ansi, utc_offset and
host_pointer from the
configuration; its own options override them.

## Example and settings

```ini
program=images/FD14LITE.img::COMMAND.COM
args=/K D:\AUTOEXEC.BAT
C=images/FD14LITE.img
D=driveD
country=358
```

| Setting | Meaning |
| --- | --- |
| `program` | Host DOS COM/EXE file, or `image.img::PATH\PROGRAM.EXE` inside an image. Required when starting the frontend without a program argument. |
| `args` | DOS command tail. `/K D:\AUTOEXEC.BAT` runs that batch file in FreeCOM and keeps the shell open. Optional. |
| `A` through `E` | Mount a host folder or FAT IMG/IMA image. A colon is allowed in the key, such as `D:`. |
| `country` | `1` for USA or `358` for Finland. Optional; the engine defaults to USA. |
| `cpu` | `386` (default), `486dx`, `586` or `686`. The latter three enable the FPU. |
| `fpu` | `none` (default on `386`) or `80387` to enable the optional 80387 FPU backend. |
| `mouse` | Boolean (`true`/`false` or `1`/`0`). Enables a COM1 serial mouse for disk boots or the experimental INT 33h mouse driver for DOS programs. |
| `ansi` | Boolean (`true`/`false` or `1`/`0`). Loads an ANSI.SYS-style console driver. |
| `headless` | Boolean (`true`/`false` or `1`/`0`). Runs the frontend without a window, interacting through the terminal (opens a window only when graphics output is active). |
| `rust_graphics` / `rust-graphics` | Boolean (`true`/`false` or `1`/`0`). Enables native Windows CGA/VGA graphics with `headless` and terminal BIOS keys. |
| `shell` | Boolean (`true`/`false` or `1`/`0`). Marks the startup program as a command shell for `headless` mode (`/K CTTY COM1`, keeps running after Esc). |
| `com1` | `console` or `tcp:PORT`. Connects COM1 to the console or a TCP port. |
| `speaker_volume` / `speaker-volume` | PC speaker volume `0..100` (`0` mutes; frontend default `5`). |
| `forms_model` / `forms-model` | Precompiled PIL instruction form table: `full` (default, all precompiled forms), `compact` (`common-forms` Cargo feature, smaller build with the most used forms), or `none` (`compact-interpreter` Cargo feature, no precompiled forms; also disables precompiled forms at runtime even on a `full` or `compact` build unless `PIL_PRECOMPILED` overrides it). |
| `ram` / `ram_mb` | Physical RAM size in MiB (`2..=1024`, optional `M`, `MB`, or `MiB` suffix; default `16`). |
| `host_pointer` / `host-pointer` | `auto` (default), `show` or `hide`: the Windows pointer over the `pil --dos-console`/`--pildos` window. `auto` hides it while the program's INT 33h cursor is on screen, so only one arrow shows; `show` keeps it for programs that draw their own pointer without the driver's; `hide` always hides it over the window. The Python terminal ignores it. |
| `own_programs` / `own-programs` | Development builds only. Drive letter `A`..`E` (default `D`) or `none`. When starting a DOS program (`pil --pildos` screen, F10, `pil --dos-console`, `--dos-session`, the Python terminal with this file), when that drive is a host folder, the programs in `programs/dos` next to this file (COM, EXE, BAT and BAS files; no sources or notes) are copied into its `PIL` folder, which is created when missing: a missing program is added, and a file of the same name is replaced only when it is an earlier version of ours (its SHA-256 is in `programs/dos/versions.sha256`). Anything else is kept. Copies of ours that earlier starts left in the drive's root are removed. When the drive is mounted, the first program's environment has `PATH=D:\PIL` (that drive's letter). The setup screen's status line says what changed. See `docs/DRIVE_D.md` on dev. |
| `utc_offset` / `utc-offset` | Time zone of the DOS clock: hours such as `2`, `-5`, `5.5`, or `+02:00`, within -12:00..+14:00. (The engine's own `--utc-offset` and session `clock` take seconds.) |
| `engine` | Path to the `pil` executable (relative to the config file, or absolute). |

Keys are case-insensitive and may appear once. Files are UTF-8, optionally with
a leading BOM, and at most 32 KiB. Blank lines and lines starting with `#` or
`;` are ignored. The older `#@program=...` and `#@args=...` syntax remains
supported as settings, rather than comments.

Values are literal: backslashes need no escaping, and paths with spaces need no
quotes. Environment variables, `~`, inline comments and quoted-path syntax are
not expanded. DOS arguments must be printable ASCII and at most 125 characters.

## Paths, multiple drives and write access

Relative host paths are based on the config file's directory, including the
image part of `program`. A config at `profiles/home.conf` uses
`../images/FD14LITE.img` to reach the repository's images folder. Absolute paths
are accepted. Windows targets can translate WSL drive-mount paths to their Windows
equivalents; use paths accessible to the host running the engine.

Images are **read-only**. Folders are **writable**: DOS file creation, changes,
renames and deletion affect that host folder. Programs can save configuration
there. There is currently no per-folder read-only option in this format.

For a config inside a subdirectory such as `profiles`:

```ini
program=../images/FD14LITE.img::COMMAND.COM
A=../images/floppy1.img
B=../images/floppy2.ima
C=../images/FD14LITE.img
D=../driveD
E=../workfiles
country=358
```

Z is reserved for the session's RAM-backed temporary drive, with `TEMP=Z:\`.
Its contents disappear when the session ends. If a standalone loaded program
starts on the empty A drive and configuration supplies C, startup selects C and
updates its initial COMSPEC and program path.

## Experimental 80387 selection

The default DOS session has **no numerical coprocessor**. To opt into the
partial 80387 implementation, use one of these startup switches:

```powershell
python tools/dos_terminal.py --fpu 80387 driveD/PROGRAM.COM
target/release/pil.exe --dos-session --fpu 80387 driveD/PROGRAM.COM
```

The session protocol also accepts `fpu 80387` or `fpu none` **before its first
`run` command**. A later change is refused so the guest never sees a reset
coprocessor halfway through execution. Snapshots report `fpu_present`, and
BIOS INT 11h plus the BDA equipment word reflect the selected device.
Without the switch, existing no-coprocessor behavior is unchanged.

**This backend is incomplete.** It handles selected x87 register operations,
IEEE memory load/store, finite arithmetic and comparisons, and selected integer
conversions. `FISTP` supports signed 16-, 32- and 64-bit destinations through
the shared conversion implementation. Integer stores obey the control word's
rounding mode, check the complete destination before writing, and pop only
after a successful store. Unsupported exceptional conversions stop explicitly.
Arithmetic uses an integer-only 80-bit implementation; supported precision,
rounding and exceptional values depend on the operation. Masked inexact results
set PE, and C1 records upward rounding where applicable. Complete x87 exception
delivery is not implemented. Some hardware-floating-point programs run, but
support for an arbitrary Turbo Pascal or other 80387 application is not guaranteed.

## Select a configuration

Selection order is:

1. Frontend `--config FILE`.
2. The `PILDOS_CONFIG` environment variable.
3. `pildos.conf` in the working directory.

These files are not combined. A missing explicit or environment-selected file
is an error. An absent default file is allowed when the program is supplied on
the command line. Starting the Python frontend without either a program argument
or a configured program produces an error. The launchers first change to the
repository directory and retain their legacy defaults when no config is selected.

```powershell
python tools/dos_terminal.py --config profiles\home.conf

# Select the same profile through the Windows launchers:
$env:PILDOS_CONFIG = 'profiles\home.conf'
.\tools\freedos.cmd
```

```sh
PILDOS_CONFIG=profiles/home.conf python tools/dos_terminal.py --headless
```

## Command-line overrides

An explicit frontend program argument replaces the configured startup program;
its arguments then come from `--args`, if supplied. When the program comes from
configuration, `--args` overrides the configured args.

Frontend `--country`, `--drive LETTER=PATH`, `--fpu`, `--speaker-volume`,
`--engine`, `--com1`, and `--utc-offset` are applied after configuration and
override those settings. Boolean flags (`--headless`, `--rust-graphics`,
`--mouse`, `--shell`, `--ansi`) enable the corresponding option even if it is
`false` or omitted in the config file. A legacy `--mount PATH` keeps the drive it supplies
instead of that config mount: normally D after loading from an image, or C for
a standalone host program. Paths supplied directly on the command line are
relative to the working directory.

```sh
python tools/dos_terminal.py --config profiles/home.conf --country 1 --drive E=workfiles
```

## Diagnostics and limits

Inspect the configured startup without executing DOS code:

```powershell
.\target\release\pil.exe --pildos-startup profiles\home.conf
```

This prints JSON containing the resolved program and argument string. On Linux
and Termux, the executable is `target/release/pil`. The lower-level
`pil --dos-session --config FILE PROGRAM` applies configured drives and country
but still requires its program argument.

Unknown keys, duplicate settings, unsupported countries and malformed lines
produce errors. If a mount fails, check that its path is relative to the config
file and accessible to the engine.

The shared configuration is used by the interpreter and supported compiled
DOS launchers. Rebuild an older standalone launcher and its matching shared
Dine library when changing runtime versions; rebuilding PIL alone does not
replace a previously distributed executable or library. See
[Native applications](NATIVE_APPLICATIONS.md) and
[Dine executables](DINE_EXECUTABLES.md) for the supported build and launch
routes, configuration precedence and limitations.

