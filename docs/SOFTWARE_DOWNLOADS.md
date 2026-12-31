# Download software for a fresh PIL installation

Run the host-side downloader with Python 3.10 or later. It uses Python's
standard library. Run these commands from the PIL installation directory:

```sh
python tools/download_software.py --list
python tools/download_software.py --sources
python tools/download_software.py --group all --unpack --dry-run
```

The preview shows every source, download destination and unpack destination
without downloading, creating directories or changing configuration. Select
individual package IDs or groups: `dos`, `cpm`, `kolibri`, `reactos`, `legacy`.
Groups can be repeated. There is no automatic download on startup.

```sh
python tools/download_software.py freedos edit doszip unzip --unpack
python tools/download_software.py --group cpm --unpack
python tools/download_software.py kolibri
python tools/download_software.py reactos msdos-source --unpack
```

| Selection | Source and contents | Use in PIL |
|---|---|---|
| `freedos` | Official FreeDOS 1.4 Lite USB distribution at ibiblio | FreeCOM shell image for Dine sessions |
| `edit`, `doszip`, `unzip`, `debug`, `doshexed` | Official FreeDOS repository: text and hex editors, file manager, ZIP tool, debugger | DOS application candidates; compatibility is not certified by a download |
| `cpm22` | Original CP/M 2.2 utilities from the Infania mirror of the Unofficial CP/M archive | COM tools for the CP/M runner; the included Xerox BIOS/system is machine-specific |
| `kolibri` | Official KolibriOS English floppy, pinned nightly build | Experimental OS media with bundled applications |
| `reactos` | Official ReactOS release ZIP (version pinned in the catalog) | OS media; see [booted PC validation](development/PC_VALIDATION.md) for guest evidence. A download is not proof of boot or application compatibility. |
| `msdos-source` | Microsoft's historical MS-DOS GitHub release, pinned commit, about 124 MB | Reference source and selected binaries; consult the publisher README |

The reviewed URLs, versions, licenses, checksums and usage notes live in
[the catalog](software/catalog.json). The `--sources` list also points to the
Internet Archive MS-DOS software collection for discovery. Individual items
there have their own rights and provenance; the tool does not bulk-download
that collection. Commercial disk sets are not included in the catalog.

## Downloads and unpacking

Archives and raw images are saved under `images/software/GROUP/ID/` by default.
Use `--destination DIR` for another download location. `images/` and `driveD/`
are git-ignored; keep third-party downloads out of project uploads.

Every download must match the catalog's pinned SHA-256. A verified cached
archive is reused. A conflicting existing archive is preserved and reported;
move it aside yourself before retrying. Publisher changes require a reviewed
catalog update, rather than automatically trusting new bytes at an old URL.
Some hashes are publisher-published; others were recorded from the documented
HTTPS download during catalog preparation. These are integrity checks, not
publisher signatures. The downloader keeps TLS certificate verification enabled.

If Python cannot use your Windows network's trusted certificates, PowerShell 7
can supply the host's HTTPS client without disabling certificate checking:

```powershell
python tools/download_software.py edit --unpack --transport powershell
```

`--timeout SECONDS` controls each transfer (default 120). A failed package is
reported, the remaining selections are attempted, and the final exit code is
nonzero if any failed. Interruptions leave no published partial archive.

`--unpack` validates ZIP paths, types, case collisions and extraction limits
before adding files. It preserves directory layouts, documentation, sources
and license files. Files already holding identical bytes are reused; a
different existing file aborts that package's unpacking before additions.
It never starts downloaded programs or runs installers. I/O failure during
the final copy can leave some newly added files; rerunning reuses those files.
Raw `.img` files need no unpack step.

DOS packages unpack into `driveD/APPS/PACKAGE/` (or `PILDRIVE`). Override with
`--dos-drive DIR` or its alias `--hd-folder DIR`. These select the software
folder; pass the same folder to PIL when launching. Existing `pildos.conf`
drive mappings are not changed or inferred: set `D=DIR` there if needed.
For example, after downloading the starter DOS tools, run these in DOS:

```dos
D:
CD \APPS\EDIT\BIN
EDIT
```

For a fresh shell setup after `freedos --unpack`, use these entries in
`pildos.conf` (paths relative to that configuration file):

```ini
program=images/software/dos/freedos/files/FD14LITE.img::COMMAND.COM
C=images/software/dos/freedos/files/FD14LITE.img
D=driveD
own_programs=D
```

Then launch `pil --pildos`. See [DOS configuration](DOS_CONFIG.md).

## Share one CP/M tree with an existing project

The downloader uses the same path resolver as `tools/makecpmshortcut.py`:

1. `--cpm-disk DIR`, when supplied;
2. the `PIL_CPM_DISK` environment variable;
3. the sibling `../z80-cpm/disks` when it exists and PIL's local `cpm_disks`
   has no files;
4. PIL's local `cpm_disks` for a new installation.

Explicit and environment paths may be absolute; relative ones resolve from
the PIL installation directory. The tool neither clones nor copies the
existing CP/M project. `--dry-run` prints which tree it found.

Save the existing disk location for the current Windows user, from PIL's
installation directory in PowerShell:

```powershell
$env:PIL_CPM_DISK = (Resolve-Path ../z80-cpm/disks).Path
[Environment]::SetEnvironmentVariable('PIL_CPM_DISK', $env:PIL_CPM_DISK, 'User')
python tools/download_software.py --group cpm --unpack --dry-run
python tools/makecpmshortcut.py
```

This changes the current user's environment, needs no administrator rights,
and applies to newly started applications. Restart PIL/terminals that were
already running. Regenerate an existing CP/M shortcut after changing the
variable: shortcuts retain the disk path chosen when they were created.

On Linux/macOS, set it for the shell and add the export to your shell startup
file if desired (run the assignment from the PIL directory):

```sh
export PIL_CPM_DISK="$(cd ../z80-cpm/disks && pwd)"
python3 tools/makecpmshortcut.py
```

The CP/M runner itself accepts `--disk`; pass the shared location explicitly:

```powershell
cargo run --release -p pil-z80 --example pil_cpm -- --disk "$env:PIL_CPM_DISK"
```

```sh
cargo run --release -p pil-z80 --example pil_cpm -- --disk "$PIL_CPM_DISK"
```

CP/M tools unpack into drive A, user 0; `--cpm-drive B` selects another drive.
An existing flat drive stays flat; an existing `A/0` layout keeps user areas.
Before writing, the tool checks all drives/user areas for byte-identical
files and reuses them in place. If all catalogued COM utilities already
exist, the whole package download is skipped. Different versions in the
target directory are kept and reported as conflicts. No second disk tree
is created to work around a conflict.

## Share downloaded files with booted operating systems: `--hd-folder`

PIL's general boot interface can present a host folder as a FAT16 hard disk.
Use the downloader's software folder with **`--hd-folder DIR` on PIL itself**:

```sh
python tools/download_software.py edit unzip --unpack --hd-folder driveD
pil --dos-console --boot images/software/kolibri/kolibri/kolibri.img --hd-folder driveD
```

The boot command illustrates attaching the shared folder; downloading this
KolibriOS build does not verify its boot path. The same `--hd-folder` option
works with other booted guests and with `--boot-probe`. A guest must support
the emulated hardware and FAT16 to use the disk. In Dine DOS sessions use
`D=driveD` or `--mount driveD`; CP/M uses its `--disk` directory tree.

Keep the attached folder small: the current folder disk accepts at most
16 MiB per file, 128 MiB total and 8,000 entries. Keep large OS ZIPs and ISO
files in `images/software`, outside that folder. The folder becomes a
temporary FAT16 disk for the run, with long names represented as DOS aliases.
The guest's changed and new files are copied back when the run ends; deletes
and renames do not remove the original host files. Flush guest buffers before
closing (for example `sync` under Linux). See the
[boot and folder-disk guide](https://github.com/pyTony/PIL-Processor-Instruction-Language/blob/dev/docs/BOOT.md#a-host-folder-as-a-disk).

## Maintaining the catalog

Add publisher or established archive URLs, license information and an exact
SHA-256 after reviewing a new package. Versioned URLs are preferred. Entries
with mutable URLs fail closed when the bytes change. Do not copy downloaded
guest software or specialize PIL/Dine execution code for a catalog entry.

Offline regression checks:

```sh
python -m unittest discover -s tests/ci -p test_download_software.py -v
python tools/check_portable_paths.py --self-test
python tools/check_program_specific.py --self-test
```
