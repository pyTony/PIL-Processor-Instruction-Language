# PIL Launcher

This self-contained directory holds the graphical **PIL Launcher**, its prepared
icons (`icons/`), the single desktop shortcut maker, the integrated software
catalog UI, and the Windows/Linux installer and updater.

## Launch

- **Windows:** double-click `launcher\PILlauncher.cmd`
- **Linux / macOS:** run `sh launcher/PILlauncher.sh`

If Python 3.10+ with Tkinter is available, the full graphical launcher opens.
Otherwise, `PILlauncher.cmd` / `PILlauncher.sh` fall back to the built-in Rust
profile launcher (`pil --launcher`).

## Run the same OS twice

Use **Fresh start**, then **New session…** on the same tile. For fixed
disks the graphical launcher defaults to **Private copy (ask on exit)**
even for the first window. Each guest reads the same base image and writes
to its own journal seeded from the default `IMAGE.pilcow` if present.
Shut down any older direct writer or default journal writer before starting.

In **Settings → Sessions**, select **Separate terminal** for a console per
guest (Windows console or `xterm`). Use **Named session** with a distinct
name per guest to keep changes across launches. A new name can start from
the base or copy the default journal once. Reusing the name reopens it.
Private sessions discard changes to shared host folders.

Keep the launcher open and shut down the guest normally. For each automatic
private disk, **Yes** updates the default journal for future private or
persistent launches and backs up any previous journal. **No** discards the
copy. **Cancel** keeps it under the displayed name. If another guest updated
the default first, the launcher keeps your copy and refuses to overwrite
the newer changes. Reopen a kept copy by entering the name from
`IMAGE.pilcow.sessions/session-NAME.pilcow` in a named session.
The image itself stays unchanged. Direct boots bypass the journal.
Resuming a snapshot uses the saved machine state and skips this workflow.

For a named session on the command line, add `--cow-session lab1 --cow-copy`
to the boot command. In the built-in profile editor use **COW session**,
**Copy .pilcow** and **New terminal** (`cow_session=lab1`, `cow_copy=true`
and `separate_terminal=true`). Leave **Discard writes** off.

## Performance graphs

Fresh start and Resume in the graphical launcher start a new performance
CSV in the project root for each OS session. The list includes both
`PILpc-perf-*.csv` and older `PILdos-perf-*.csv` files, newest first. Select **Performance graphs…**
beside **Snapshots**, then **Open graph** to view the newest report in
your browser. The list shows local modification times. Pick an older run
or use **Browse…** for another folder. Wait for the first complete sample
and reopen the graph to include newer rows. The viewer writes a temporary
SVG and leaves files beside the CSV unchanged.

Use **Diagnostics > Toggle live performance monitor** in the guest window
to stop logging. Set `PIL_PERF_LOG=0` before starting the launcher to opt
out of automatic logging. Saved CSVs remain until you remove them.

## Single desktop shortcut

Create one **PIL Launcher** shortcut on your desktop (and Linux application menu):

```sh
python launcher/make_launcher_shortcut.py
```

## Included tools

| File | Purpose |
| --- | --- |
| `PILlauncher.cmd`, `PILlauncher.sh` | Cross-platform launcher entry points (with Rust fallback). |
| `pil_launcher.py` | Main window: guest cards, snapshots, launch settings, **Downloads…**, and **Setup / Install…**. |
| `pil_installer.py` | Check prerequisites (Rust, Cargo, C build tools, optional Python/Tk, X11 headers), download/update PIL `main`, and build `pil` / `pil_cpm`. |
| `make_launcher_shortcut.py` | Creates the single desktop shortcut for PIL Launcher. |
| `pil_media.py` | Self-contained discovery helpers for engines, images, configs, icons, and CP/M disks. |
| `pil_launch_settings.py` | Per-launch settings editor and optional local browser proxy helper. |
| `pil_snapshots.py` | Reads `PILSTAT1` snapshot metadata and reconnects media in copy-on-write mode. |
| `icons/` | Prepared `.ico` and `.png` logos (`PILlauncher`, `PILdos`, `PILcpm`, `PILkolibri`, `PILlinux`). |

## Installer CLI (optional headless use)

```sh
python launcher/pil_installer.py check
python launcher/pil_installer.py install-deps            # dry-run; add --yes to execute
python launcher/pil_installer.py update --branch main
python launcher/pil_installer.py build --cpm
```

All prerequisite installs require explicit confirmation (`--yes` on the CLI or
the confirmation prompt in the GUI).

## Documentation & features

- [Overview & features](../README.md)
- [Usage reference](../docs/USAGE.md)
- [Runnable examples](../docs/EXAMPLES.md)
- [Python extras & tools](../docs/PYTHON_EXTRAS.md)
