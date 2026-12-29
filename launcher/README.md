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
| `icons/` | Prepared `.ico` and `.png` logos (`PILdos`, `PILcpm`, `PILkolibri`, `PILlinux`). |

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
