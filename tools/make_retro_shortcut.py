"""Create a "PIL Retro" Desktop shortcut for the native retro software browser.

Windows: puts "PIL Retro.lnk" on the Desktop, starting tools/PILmedia.vbs
with launcher/icons/PILdos.ico as its icon and the repository root as its working directory.
"""
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parent.parent
launcher = root / "tools" / "PILmedia.vbs"
icon = root / "launcher" / "icons" / "PILdos.ico"


def quote(value):
    return "'" + str(value).replace("'", "''") + "'"


def windows():
    if not launcher.is_file():
        raise SystemExit(f"Missing launcher: {launcher}")

    script = f"""
$desktop = [Environment]::GetFolderPath('Desktop')
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut((Join-Path $desktop 'PIL Retro.lnk'))
$link.TargetPath = {quote(launcher)}
$link.WorkingDirectory = {quote(root)}
$link.IconLocation = {quote(str(icon) + ',0')}
$link.Description = 'Retro software browser and DOS launch menu'
$link.Save()
"""
    subprocess.run(
        ["powershell.exe", "-NoProfile", "-Command", script],
        check=True,
    )
    import ctypes
    ctypes.windll.shell32.SHChangeNotify(0x08000000, 0x0000, None, None)
    print(f"Created PIL Retro Desktop shortcut.\nTarget: {launcher}\nStart in: {root}")


if __name__ == "__main__":
    if sys.platform != "win32":
        raise SystemExit("PIL Retro shortcut creation is currently supported on Windows only.")
    windows()
