#!/usr/bin/env python3
"""Create a single desktop shortcut for PIL Launcher.

Windows: writes "PIL Launcher.lnk" on the Desktop targeting
`launcher/PILlauncher.cmd` with `launcher/icons/PILlauncher.ico`.
Linux: writes `pil-launcher.desktop` into `~/.local/share/applications`
(and the Desktop folder if present) targeting `launcher/PILlauncher.sh`
with `launcher/icons/PILlauncher.png`.
"""
from __future__ import annotations

from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def ps_quote(value: object) -> str:
    return "'" + str(value).replace("'", "''") + "'"


def desktop_quote(value: object) -> str:
    text = str(value)
    for ch in ("\\", '"', "`", "$"):
        text = text.replace(ch, "\\" + ch)
    return '"' + text + '"'


def desktop_folder(home: Path) -> Path | None:
    try:
        out = subprocess.run(
            ["xdg-user-dir", "DESKTOP"], capture_output=True, text=True, check=True
        ).stdout.strip()
        folder = Path(out)
        if out and folder != home and folder.is_dir():
            return folder
    except (OSError, subprocess.CalledProcessError):
        pass
    folder = home / "Desktop"
    return folder if folder.is_dir() else None


def _write_executable(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    path.chmod(0o755)


def windows_shortcut_script(root: Path = ROOT) -> tuple[str, Path, Path]:
    launcher = root / "launcher" / "PILlauncher.cmd"
    icon = root / "launcher" / "icons" / "PILlauncher.ico"
    if not launcher.is_file():
        raise FileNotFoundError(f"Missing launcher script: {launcher}")
    icon_line = f"$link.IconLocation = {ps_quote(str(icon) + ',0')}\n" if icon.is_file() else ""
    script = (
        "$desktop = [Environment]::GetFolderPath('Desktop')\n"
        "$shell = New-Object -ComObject WScript.Shell\n"
        "$link = $shell.CreateShortcut((Join-Path $desktop 'PIL Launcher.lnk'))\n"
        f"$link.TargetPath = {ps_quote(launcher)}\n"
        f"$link.WorkingDirectory = {ps_quote(root)}\n"
        f"{icon_line}"
        "$link.Description = 'PIL Launcher'\n"
        "$link.Save()\n"
    )
    return script, launcher, icon


def unix_desktop_entry(root: Path = ROOT) -> tuple[str, Path, Path]:
    launcher = root / "launcher" / "PILlauncher.sh"
    icon = root / "launcher" / "icons" / "PILlauncher.png"
    if not launcher.is_file():
        raise FileNotFoundError(f"Missing launcher script: {launcher}")
    exec_line = f"sh {desktop_quote(launcher)}"
    entry = "\n".join([
        "[Desktop Entry]",
        "Type=Application",
        "Name=PIL Launcher",
        "Comment=Launch PIL guests, downloads, and setup",
        f"Exec={exec_line}",
        f"Path={root}",
        f"Icon={icon}",
        "Terminal=false",
        "Categories=System;Emulator;",
        "",
    ])
    return entry, launcher, icon


def create_shortcut(root: Path = ROOT) -> str:
    """Create the desktop shortcut for the current OS and return a short summary."""
    root = Path(root).resolve()
    if sys.platform == "win32":
        script, launcher, _ = windows_shortcut_script(root)
        subprocess.run(["powershell.exe", "-NoProfile", "-Command", script], check=True)
        try:
            import ctypes
            ctypes.windll.shell32.SHChangeNotify(0x08000000, 0x0000, None, None)
        except (AttributeError, OSError):
            pass
        return f"Created PIL Launcher.lnk pointing to {launcher}"
    entry, launcher, _ = unix_desktop_entry(root)
    launcher.chmod(0o755)
    home = Path.home()
    written = []
    menu_entry = home / ".local" / "share" / "applications" / "pil-launcher.desktop"
    _write_executable(menu_entry, entry)
    written.append(str(menu_entry))
    folder = desktop_folder(home)
    if folder:
        desk_entry = folder / "pil-launcher.desktop"
        _write_executable(desk_entry, entry)
        written.append(str(desk_entry))
    return "Created PIL Launcher shortcut: " + ", ".join(written)


def main() -> int:
    print(create_shortcut(ROOT))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
