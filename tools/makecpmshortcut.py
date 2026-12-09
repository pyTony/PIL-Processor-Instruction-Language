"""Create a PIL CP/M shortcut for the interactive pil_cpm shell.

The shortcut launches the Rust `pil_cpm` example directly and mounts a
persistent `cpm_disks` directory as CP/M drives. Build it first with:
    cargo build --release -p pil-z80 --example pil_cpm

Windows creates "PIL CP-M.lnk" on the Desktop. Linux creates a desktop-menu
entry and, when available, a Desktop entry. Termux also gets a Termux:Widget
shortcut. Rerun after moving the checkout to refresh absolute paths.
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parent.parent
default_disk_root = root / "cpm_disks"
icon = root / "tools" / "PILcpm.ico"
png = root / "tools" / "PILcpm.png"


def executable_candidates():
    name = "pil_cpm.exe" if sys.platform == "win32" else "pil_cpm"
    explicit = os.environ.get("PIL_CPM_ENGINE")
    if explicit:
        path = Path(explicit).expanduser()
        if not path.is_absolute():
            path = root / path
        return [path]
    return [
        root / "target" / "release" / "examples" / name,
        root / "target" / "debug" / "examples" / name,
    ]


def has_disk_files(disk_dir):
    return disk_dir.is_dir() and any(p.is_file() for p in disk_dir.rglob("*"))


def resolve_disk_root(explicit):
    raw = explicit or os.environ.get("PIL_CPM_DISK")
    if not raw:
        sibling = root.parent / "z80-cpm" / "disks"
        if not has_disk_files(default_disk_root) and sibling.is_dir():
            return sibling
        return default_disk_root
    path = Path(raw).expanduser()
    return path if path.is_absolute() else (root / path)


def validate_setup(disk_root):
    engines = executable_candidates()
    if not any(path.is_file() for path in engines):
        raise SystemExit(
            f"No pil_cpm executable found in {root}.\n"
            "Build it with: cargo build --release -p pil-z80 --example pil_cpm\n"
            "Or set PIL_CPM_ENGINE to an existing executable."
        )
    if not disk_root.is_dir():
        disk_root.joinpath("A", "0").mkdir(parents=True, exist_ok=True)


def powershell_quote(value):
    return "'" + str(value).replace("'", "''") + "'"


def windows(disk_root, charset):
    engine = next(path for path in executable_candidates() if path.is_file())
    chosen_icon = icon
    if not chosen_icon.is_file() and png.is_file():
        try:
            from PIL import Image

            logo = Image.open(png).convert("RGBA")
            logo.thumbnail((256, 256), Image.Resampling.LANCZOS)
            canvas = Image.new("RGBA", (256, 256))
            canvas.alpha_composite(
                logo, ((256 - logo.width) // 2, (256 - logo.height) // 2)
            )
            canvas.save(
                chosen_icon, format="ICO",
                sizes=[(n, n) for n in (16, 24, 32, 48, 64, 128, 256)],
            )
        except ImportError:
            fallback = root / "tools" / "PILdos.ico"
            if fallback.is_file():
                chosen_icon = fallback
    args_list = [f'--disk "{disk_root}"']
    if charset:
        args_list.append(f"--charset {charset}")
    args_str = " ".join(args_list)
    desktop = (
        "$desktop = [Environment]::GetFolderPath('Desktop')\n"
        "$shell = New-Object -ComObject WScript.Shell\n"
        "$link = $shell.CreateShortcut((Join-Path $desktop 'PIL CP-M.lnk'))\n"
        f"$link.TargetPath = {powershell_quote(engine)}\n"
        f"$link.Arguments = {powershell_quote(args_str)}\n"
        f"$link.WorkingDirectory = {powershell_quote(root)}\n"
        f"$link.IconLocation = {powershell_quote(str(chosen_icon) + ',0')}\n"
        "$link.Description = 'PIL CP/M 2.2'\n"
        "$link.Save()"
    )
    subprocess.run(
        ["powershell.exe", "-NoProfile", "-Command", desktop],
        check=True,
    )
    import ctypes
    ctypes.windll.shell32.SHChangeNotify(0x08000000, 0x0000, None, None)
    print(f"Created PIL CP-M Desktop shortcut.\nTarget: {engine}\nDisk: {disk_root}")


def desktop_folder(home):
    try:
        out = subprocess.run(
            ["xdg-user-dir", "DESKTOP"],
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()
        folder = Path(out)
        if out and folder != home and folder.is_dir():
            return folder
    except (OSError, subprocess.CalledProcessError):
        pass
    folder = home / "Desktop"
    return folder if folder.is_dir() else None


def desktop_quote(value):
    text = str(value)
    for ch in ("\\", '"', "`", "$"):
        text = text.replace(ch, "\\" + ch)
    return '"' + text + '"'


def write_executable(path, content):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    path.chmod(0o755)
    print(f"Wrote {path}")


def unix(disk_root, charset):
    engine = next(path for path in executable_candidates() if path.is_file())
    home = Path.home()
    termux = "TERMUX_VERSION" in os.environ or "com.termux" in os.environ.get("PREFIX", "")
    extra = f" --charset {charset}" if charset else ""
    exec_line = f"{desktop_quote(engine)} --disk {desktop_quote(disk_root)}{extra}"
    entry = "\n".join([
        "[Desktop Entry]",
        "Type=Application",
        "Name=PIL CP/M",
        "Comment=Interactive Z80 CP/M 2.2 shell",
        f"Exec={exec_line}",
        f"Path={root}",
        f"Icon={png}",
        "Terminal=true",
        "Categories=System;Emulator;",
        "",
    ])
    write_executable(home / ".local/share/applications/pil-cpm.desktop", entry)
    folder = desktop_folder(home)
    if folder:
        write_executable(folder / "pil-cpm.desktop", entry)

    if termux:
        widget = "\n".join([
            "#!/data/data/com.termux/files/usr/bin/sh",
            "# PIL CP/M 2.2 for Termux:Widget.",
            f"cd {desktop_quote(root)}",
            f"exec {desktop_quote(engine)} --disk {desktop_quote(disk_root)}{extra}",
            "",
        ])
        write_executable(home / ".shortcuts" / "PIL CP-M", widget)
    print(f"Created PIL CP/M shortcut.\nTarget: {engine}\nDisk: {disk_root}")


def parse_args(argv):
    ap = argparse.ArgumentParser(description="Create a PIL CP/M desktop/menu shortcut.")
    ap.add_argument("--disk", help="CP/M disk root directory (default: cpm_disks or PIL_CPM_DISK)")
    ap.add_argument("--charset", choices=["ascii", "fi", "cp437"],
                    default=os.environ.get("PIL_CPM_CHARSET") or None,
                    help="Console charset flag to pass to pil_cpm")
    return ap.parse_args(argv)


if __name__ == "__main__":
    ns = parse_args(sys.argv[1:])
    disk_root = resolve_disk_root(ns.disk)
    validate_setup(disk_root)
    if sys.platform == "win32":
        windows(disk_root, ns.charset)
    else:
        unix(disk_root, ns.charset)
