"""Create Windows (.lnk) and Linux/X11 (.desktop) shortcuts for booting OS images in PIL.

Uses the general tools/PILboot.vbs (Windows) and tools/PILboot.sh (Linux/X11) launchers,
which start `pil --dos-console --window --boot|--boot-hd <image> [--hd-image <disk>] --cpu <cpu> --ram <mb> [--net]`.

Usage:
  python tools/make_os_shortcuts.py              # create KolibriOS + Linux + ReactOS shortcuts
  python tools/make_os_shortcuts.py --kolibri    # KolibriOS shortcut only
  python tools/make_os_shortcuts.py --linux      # Linux ISO shortcut with companion HDD
  python tools/make_os_shortcuts.py --reactos    # ReactOS HDD (or ISO fallback) shortcut
  python tools/make_os_shortcuts.py --name "PIL Custom" --image images/foo.iso --hd-image images/disk.img --ram 512 --net
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
PNG = ROOT / "tools/PILdos.png"
ICO = ROOT / "tools/PILdos.ico"


def find_engine():
    executable = "pil.exe" if sys.platform == "win32" else "pil"
    explicit = os.environ.get("PILDOS_ENGINE")
    candidates = [Path(explicit).expanduser()] if explicit else [
        folder / executable for folder in (ROOT, ROOT / "target/release", ROOT / "target/debug")
    ]
    for path in candidates:
        if path.is_file():
            return path
    raise SystemExit(
        f"No PIL engine in {ROOT}.\nRun `cargo build --release --locked` first, then rerun this script."
    )


def find_image(env_var, patterns):
    explicit = os.environ.get(env_var)
    if explicit:
        p = Path(explicit).expanduser()
        if not p.is_absolute():
            p = ROOT / p
        return p if p.is_file() else None
    images_dir = ROOT / "images"
    if not images_dir.is_dir():
        return None
    for pat in patterns:
        matches = sorted(images_dir.glob(pat))
        if matches:
            return matches[-1]
    return None


def ps_quote(value):
    return "'" + str(value).replace("'", "''") + "'"


def desktop_quote(value):
    text = str(value)
    for ch in ("\\", '"', "`", "$"):
        text = text.replace(ch, "\\" + ch)
    return '"' + text + '"'


def desktop_folder(home):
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


def write_executable(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    path.chmod(0o755)
    print(f"Wrote {path}")


def create_windows_shortcut(name, description, boot_args, ico_path=ICO, png_path=PNG):
    launcher = ROOT / "tools/PILboot.vbs"
    if not launcher.is_file():
        raise SystemExit(f"Missing launcher: {launcher}")
    args_str = " ".join(
        f'"{a}"' if " " in str(a) else str(a) for a in boot_args
    )
    chosen_ico = ico_path
    if not chosen_ico.is_file() and png_path.is_file():
        try:
            from PIL import Image

            logo = Image.open(png_path).convert("RGBA")
            logo.thumbnail((256, 256), Image.Resampling.LANCZOS)
            canvas = Image.new("RGBA", (256, 256))
            canvas.alpha_composite(
                logo, ((256 - logo.width) // 2, (256 - logo.height) // 2)
            )
            canvas.save(
                chosen_ico, format="ICO",
                sizes=[(n, n) for n in (16, 24, 32, 48, 64, 128, 256)],
            )
        except ImportError:
            if ICO.is_file():
                chosen_ico = ICO
    elif not chosen_ico.is_file() and ICO.is_file():
        chosen_ico = ICO
    icon_loc = f"{chosen_ico},0" if chosen_ico.is_file() else ""
    script = f"""
$desktop = [Environment]::GetFolderPath('Desktop')
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut((Join-Path $desktop {ps_quote(name + '.lnk')}))
$link.TargetPath = {ps_quote(launcher)}
$link.Arguments = {ps_quote(args_str)}
$link.WorkingDirectory = {ps_quote(ROOT)}
if ({ps_quote(icon_loc)} -ne '') {{ $link.IconLocation = {ps_quote(icon_loc)} }}
$link.Description = {ps_quote(description)}
$link.Save()
"""
    subprocess.run(["powershell.exe", "-NoProfile", "-Command", script], check=True)
    import ctypes
    ctypes.windll.shell32.SHChangeNotify(0x08000000, 0x0000, None, None)
    print(f"Created Windows Desktop shortcut: {name}.lnk\n  Args: {args_str}")


def create_unix_shortcut(slug, name, description, boot_args, png_path=PNG):
    launcher = ROOT / "tools/PILboot.sh"
    if not launcher.is_file():
        raise SystemExit(f"Missing launcher: {launcher}")
    launcher.chmod(0o755)
    exec_line = " ".join(desktop_quote(a) for a in [launcher, *boot_args])
    chosen_png = png_path if png_path.is_file() else PNG
    entry = "\n".join([
        "[Desktop Entry]",
        "Type=Application",
        f"Name={name}",
        f"Comment={description}",
        f"Exec={exec_line}",
        f"Path={ROOT}",
        f"Icon={chosen_png}",
        "Terminal=false",
        "Categories=System;Emulator;",
        "",
    ])
    home = Path.home()
    write_executable(home / f".local/share/applications/{slug}.desktop", entry)
    folder = desktop_folder(home)
    if folder:
        write_executable(folder / f"{slug}.desktop", entry)
    print(f"Created X11 desktop shortcut: {name} ({slug}.desktop)")


def icons_for(slug):
    names = {
        "pil-kolibri": ("tools/PILkolibri.ico", "tools/PILkolibri.png"),
        "pil-linux": ("tools/PILlinux.ico", "tools/PILlinux.png"),
    }
    ico_rel, png_rel = names.get(slug, ("tools/PILdos.ico", "tools/PILdos.png"))
    return ROOT / ico_rel, ROOT / png_rel


def ensure_hd_image(engine, path, size_mb):
    if path.is_file():
        return path
    path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run([str(engine), "--new-hd-image", str(path), str(size_mb)], check=True)
    return path


def rel_path(path):
    return os.path.relpath(path, ROOT).replace("\\", "/") if path.is_relative_to(ROOT) else str(path)


def make_shortcut(slug, name, description, image, cpu, ram, net, boot_hd=False, hd_image=None):
    boot_flag = "--boot-hd" if boot_hd else "--boot"
    boot_args = [boot_flag, rel_path(image)]
    if hd_image is not None:
        boot_args.extend(["--hd-image", rel_path(hd_image)])
    boot_args.extend(["--cpu", cpu, "--ram", str(ram)])
    if net:
        boot_args.append("--net")
    ico_path, png_path = icons_for(slug)
    if sys.platform == "win32":
        create_windows_shortcut(name, description, boot_args, ico_path, png_path)
    else:
        create_unix_shortcut(slug, name, description, boot_args, png_path)


def main():
    parser = argparse.ArgumentParser(description="Create Windows/X11 shortcuts for booting OS images in PIL.")
    parser.add_argument("--kolibri", action="store_true", help="Create the KolibriOS shortcut")
    parser.add_argument("--linux", action="store_true", help="Create the Linux ISO shortcut")
    parser.add_argument("--reactos", action="store_true", help="Create the ReactOS shortcut")
    parser.add_argument("--name", help="Custom shortcut display name")
    parser.add_argument("--image", help="Custom boot image path (floppy, disk, or ISO)")
    parser.add_argument("--boot-hd", action="store_true", help="Boot custom --image as fixed disk (--boot-hd)")
    parser.add_argument("--hd-image", help="Companion fixed-disk image path (--hd-image)")
    parser.add_argument("--cpu", default="686", help="CPU profile (default: 686)")
    parser.add_argument("--ram", type=int, default=128, help="RAM in MiB for custom shortcut (default: 128)")
    parser.add_argument("--no-net", action="store_true", help="Disable virtual RTL8139 NAT networking")
    args = parser.parse_args()

    engine = find_engine()
    net = not args.no_net

    if args.image:
        img = Path(args.image).expanduser()
        if not img.is_absolute():
            img = ROOT / img
        if not img.is_file():
            raise SystemExit(f"Image not found: {img}")
        hd_img = None
        if args.hd_image:
            hd_img = Path(args.hd_image).expanduser()
            if not hd_img.is_absolute():
                hd_img = ROOT / hd_img
            if not hd_img.is_file():
                raise SystemExit(f"Hard disk image not found: {hd_img}")
        name = args.name or f"PIL {img.stem}"
        raw_slug = "".join(c.lower() if c.isalnum() else "-" for c in name).strip("-")
        slug = raw_slug if raw_slug.startswith("pil-") else f"pil-{raw_slug}"
        make_shortcut(slug, name, f"Boot {img.name} in PIL", img, args.cpu, args.ram, net, boot_hd=args.boot_hd, hd_image=hd_img)
        return

    any_selected = args.kolibri or args.linux or args.reactos
    want_kolibri = args.kolibri or not any_selected
    want_linux = args.linux or not any_selected
    want_reactos = args.reactos or not any_selected
    created = 0

    if want_kolibri:
        img = find_image("PIL_KOLIBRI_IMAGE", ["kolibrios*.img", "*kolibri*.img"])
        if img:
            make_shortcut("pil-kolibri", "PIL KolibriOS", "Boot KolibriOS in PIL (i686, 128 MB, NAT)", img, "686", 128, net)
            created += 1
        elif args.kolibri:
            raise SystemExit("No KolibriOS image found in images/ (set PIL_KOLIBRI_IMAGE or pass --image).")

    if want_linux:
        img = find_image("PIL_LINUX_IMAGE", ["*Core*.iso", "*core*.iso", "*.iso"])
        if img:
            hd_img = find_image("PIL_LINUX_HD", ["tinycore*.img", "linux*.img"])
            if hd_img is None:
                hd_img = ensure_hd_image(engine, ROOT / "images/tinycore-hd.img", 500)
            make_shortcut("pil-linux", "PIL Linux", "Boot Linux ISO with HDD in PIL (i686, 1024 MB, NAT)", img, "686", 1024, net, hd_image=hd_img)
            created += 1
        elif args.linux:
            raise SystemExit("No Linux ISO image found in images/ (set PIL_LINUX_IMAGE or pass --image).")

    if want_reactos:
        img = find_image("PIL_REACTOS_IMAGE", ["reactos*.img", "*reactos*.img"])
        if img:
            boot_hd = img.suffix.lower() != ".iso"
            desc = "Boot ReactOS HDD in PIL (i686, 256 MB, NAT)" if boot_hd else "Boot ReactOS ISO in PIL (i686, 256 MB, NAT)"
            make_shortcut("pil-reactos", "PIL ReactOS", desc, img, "686", 256, net, boot_hd=boot_hd)
            created += 1
        else:
            img = find_image("PIL_REACTOS_IMAGE", ["*reactos*dev-*.iso", "reactos*.iso", "*reactos*.iso"])
            if img:
                make_shortcut("pil-reactos", "PIL ReactOS", "Boot ReactOS ISO in PIL (i686, 256 MB, NAT)", img, "686", 256, net)
                created += 1
            elif args.reactos:
                raise SystemExit("No ReactOS image found in images/ (set PIL_REACTOS_IMAGE or pass --image).")

    if created == 0:
        raise SystemExit("No matching OS images found in images/. Pass --image PATH to create a custom shortcut.")


if __name__ == "__main__":
    main()
