"""Create Windows (.lnk) and Linux/X11 (.desktop) shortcuts for booting OS images in PIL.

Uses the general tools/PILboot.vbs (Windows) and tools/PILboot.sh (Linux/X11) launchers,
which start `pil --dos-console --window --boot|--boot-hd <image> [--hd-image <disk>] --cpu <cpu> --ram <mb> [--mouse] [--net]`
(or `--config <file> [--mouse] [--net]` for profile-based shortcuts such as Windows 95).

Usage:
  python tools/make_os_shortcuts.py              # create KolibriOS + Linux + ReactOS + Windows 95 shortcuts
  python tools/make_os_shortcuts.py --kolibri    # KolibriOS shortcut only
  python tools/make_os_shortcuts.py --linux      # Linux HDD (if bootable) or ISO + companion HDD shortcut
  python tools/make_os_shortcuts.py --reactos    # ReactOS HDD (or ISO fallback) shortcut
  python tools/make_os_shortcuts.py --win95      # Windows 95 win95.conf (or HDD fallback) shortcut
  python tools/make_os_shortcuts.py --root DIR   # target a different PIL checkout root
  python tools/make_os_shortcuts.py --no-mouse   # omit explicit --mouse
  python tools/make_os_shortcuts.py --name "PIL Custom" --image images/foo.iso --hd-image images/disk.img --ram 512 --net
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys

DEFAULT_ROOT = Path(__file__).resolve().parent.parent
ROOT = DEFAULT_ROOT


def find_engine(root):
    executable = "pil.exe" if sys.platform == "win32" else "pil"
    explicit = os.environ.get("PILDOS_ENGINE")
    candidates = [Path(explicit).expanduser()] if explicit else [
        folder / executable for folder in (root, root / "target/release", root / "target/debug")
    ]
    for path in candidates:
        if path.is_file():
            return path
    raise SystemExit(
        f"No PIL engine in {root}.\nRun `cargo build --release --locked` first, then rerun this script."
    )


def find_image(root, env_var, patterns):
    explicit = os.environ.get(env_var)
    if explicit:
        p = Path(explicit).expanduser()
        if not p.is_absolute():
            p = root / p
        return p if p.is_file() else None
    images_dir = root / "images"
    if not images_dir.is_dir():
        return None
    for pat in patterns:
        matches = sorted(images_dir.glob(pat))
        if matches:
            return matches[-1]
    return None


def find_config(root, env_var, default_rel):
    explicit = os.environ.get(env_var)
    if explicit:
        p = Path(explicit).expanduser()
        if not p.is_absolute():
            p = root / p
        return p if p.is_file() else None
    candidate = root / default_rel
    return candidate if candidate.is_file() else None


def has_mbr_boot_signature(path):
    try:
        with path.open("rb") as fh:
            mbr = fh.read(512)
        return len(mbr) == 512 and mbr[510:512] == b"\x55\xaa"
    except OSError:
        return False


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


def create_windows_shortcut(root, name, description, boot_args, ico_path=None, png_path=None):
    default_ico = root / "launcher/icons/PILdos.ico"
    default_png = root / "launcher/icons/PILdos.png"
    ico_path = ico_path or default_ico
    png_path = png_path or default_png
    launcher = root / "tools/PILboot.vbs"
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
            if default_ico.is_file():
                chosen_ico = default_ico
    elif not chosen_ico.is_file() and default_ico.is_file():
        chosen_ico = default_ico
    icon_loc = f"{chosen_ico},0" if chosen_ico.is_file() else ""
    script = f"""
$desktop = [Environment]::GetFolderPath('Desktop')
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut((Join-Path $desktop {ps_quote(name + '.lnk')}))
$link.TargetPath = {ps_quote(launcher)}
$link.Arguments = {ps_quote(args_str)}
$link.WorkingDirectory = {ps_quote(root)}
if ({ps_quote(icon_loc)} -ne '') {{ $link.IconLocation = {ps_quote(icon_loc)} }}
$link.Description = {ps_quote(description)}
$link.Save()
"""
    subprocess.run(["powershell.exe", "-NoProfile", "-Command", script], check=True)
    import ctypes
    ctypes.windll.shell32.SHChangeNotify(0x08000000, 0x0000, None, None)
    print(f"Created Windows Desktop shortcut: {name}.lnk\n  Args: {args_str}")


def create_unix_shortcut(root, slug, name, description, boot_args, png_path=None):
    default_png = root / "launcher/icons/PILdos.png"
    png_path = png_path or default_png
    launcher = root / "tools/PILboot.sh"
    if not launcher.is_file():
        raise SystemExit(f"Missing launcher: {launcher}")
    launcher.chmod(0o755)
    exec_line = " ".join(desktop_quote(a) for a in [launcher, *boot_args])
    chosen_png = png_path if png_path.is_file() else default_png
    entry = "\n".join([
        "[Desktop Entry]",
        "Type=Application",
        f"Name={name}",
        f"Comment={description}",
        f"Exec={exec_line}",
        f"Path={root}",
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


def icons_for(slug, root=None):
    base = root or ROOT
    names = {
        "pil-kolibri": ("launcher/icons/PILkolibri.ico", "launcher/icons/PILkolibri.png"),
        "pil-linux": ("launcher/icons/PILlinux.ico", "launcher/icons/PILlinux.png"),
        "pil-win95": ("launcher/icons/PILwin95.ico", "launcher/icons/PILwin95.png"),
    }
    ico_rel, png_rel = names.get(slug, ("launcher/icons/PILdos.ico", "launcher/icons/PILdos.png"))
    return base / ico_rel, base / png_rel


def ensure_hd_image(engine, path, size_mb):
    if path.is_file():
        return path
    path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run([str(engine.with_name("pil-files"+engine.suffix)), "--new-hd-image", str(path), str(size_mb)], check=True)
    return path


def rel_path(root, path):
    return os.path.relpath(path, root).replace("\\", "/") if path.is_relative_to(root) else str(path)


def emit_shortcut(root, slug, name, description, boot_args):
    ico_path, png_path = icons_for(slug, root)
    if sys.platform == "win32":
        create_windows_shortcut(root, name, description, boot_args, ico_path, png_path)
    else:
        create_unix_shortcut(root, slug, name, description, boot_args, png_path)


def make_shortcut(root, slug, name, description, image, cpu, ram, net, mouse=True, boot_hd=False, hd_image=None):
    boot_flag = "--boot-hd" if boot_hd else "--boot"
    boot_args = [boot_flag, rel_path(root, image)]
    if hd_image is not None:
        boot_args.extend(["--hd-image", rel_path(root, hd_image)])
    boot_args.extend(["--cpu", cpu, "--ram", str(ram)])
    if mouse:
        boot_args.append("--mouse")
    if net:
        boot_args.append("--net")
    emit_shortcut(root, slug, name, description, boot_args)


def make_config_shortcut(root, slug, name, description, config_path, net, mouse=True):
    boot_args = ["--config", rel_path(root, config_path)]
    if mouse:
        boot_args.append("--mouse")
    if net:
        boot_args.append("--net")
    emit_shortcut(root, slug, name, description, boot_args)


def main():
    parser = argparse.ArgumentParser(description="Create Windows/X11 shortcuts for booting OS images in PIL.")
    parser.add_argument("--root", type=Path, default=DEFAULT_ROOT, help="PIL checkout root directory")
    parser.add_argument("--kolibri", action="store_true", help="Create the KolibriOS shortcut")
    parser.add_argument("--linux", action="store_true", help="Create the Linux shortcut (HDD if bootable, else ISO + HDD)")
    parser.add_argument("--reactos", action="store_true", help="Create the ReactOS shortcut")
    parser.add_argument("--win95", action="store_true", help="Create the Windows 95 shortcut")
    parser.add_argument("--name", help="Custom shortcut display name")
    parser.add_argument("--image", help="Custom boot image path (floppy, disk, or ISO)")
    parser.add_argument("--boot-hd", action="store_true", help="Boot custom --image as fixed disk (--boot-hd)")
    parser.add_argument("--hd-image", help="Companion fixed-disk image path (--hd-image)")
    parser.add_argument("--cpu", default="686", help="CPU profile (default: 686)")
    parser.add_argument("--ram", type=int, default=128, help="RAM in MiB for custom shortcut (default: 128)")
    parser.add_argument("--no-mouse", action="store_true", help="Do not pass explicit --mouse")
    parser.add_argument("--no-net", action="store_true", help="Disable virtual RTL8139 NAT networking")
    args = parser.parse_args()

    root = args.root.resolve()
    engine = find_engine(root)
    net = not args.no_net
    mouse = not args.no_mouse

    if args.image:
        img = Path(args.image).expanduser()
        if not img.is_absolute():
            img = root / img
        if not img.is_file():
            raise SystemExit(f"Image not found: {img}")
        hd_img = None
        if args.hd_image:
            hd_img = Path(args.hd_image).expanduser()
            if not hd_img.is_absolute():
                hd_img = root / hd_img
            if not hd_img.is_file():
                raise SystemExit(f"Hard disk image not found: {hd_img}")
        name = args.name or f"PIL {img.stem}"
        raw_slug = "".join(c.lower() if c.isalnum() else "-" for c in name).strip("-")
        slug = raw_slug if raw_slug.startswith("pil-") else f"pil-{raw_slug}"
        make_shortcut(root, slug, name, f"Boot {img.name} in PIL", img, args.cpu, args.ram, net, mouse=mouse, boot_hd=args.boot_hd, hd_image=hd_img)
        return

    any_selected = args.kolibri or args.linux or args.reactos or args.win95
    want_kolibri = args.kolibri or not any_selected
    want_linux = args.linux or not any_selected
    want_reactos = args.reactos or not any_selected
    want_win95 = args.win95 or not any_selected
    created = 0

    if want_kolibri:
        img = find_image(root, "PIL_KOLIBRI_IMAGE", ["kolibrios*.img", "*kolibri*.img"])
        if img:
            make_shortcut(root, "pil-kolibri", "PIL KolibriOS", "Boot KolibriOS in PIL (i686, 128 MB, NAT)", img, "686", 128, net, mouse=mouse)
            created += 1
        elif args.kolibri:
            raise SystemExit("No KolibriOS image found in images/ (set PIL_KOLIBRI_IMAGE or pass --image).")

    if want_linux:
        hd_img = find_image(root, "PIL_LINUX_HD", ["tinycore*.img", "linux*.img"])
        if hd_img is not None and has_mbr_boot_signature(hd_img):
            make_shortcut(root, "pil-linux", "PIL Linux", "Boot Linux HDD in PIL (i686, 1024 MB, NAT)", hd_img, "686", 1024, net, mouse=mouse, boot_hd=True)
            created += 1
        else:
            img = find_image(root, "PIL_LINUX_IMAGE", ["*Core*.iso", "*core*.iso", "*.iso"])
            if img:
                if hd_img is None:
                    hd_img = ensure_hd_image(engine, root / "images/tinycore-hd.img", 500)
                make_shortcut(root, "pil-linux", "PIL Linux", "Boot Linux ISO with HDD in PIL (i686, 1024 MB, NAT)", img, "686", 1024, net, mouse=mouse, hd_image=hd_img)
                created += 1
            elif args.linux:
                raise SystemExit("No Linux ISO image found in images/ (set PIL_LINUX_IMAGE or pass --image).")

    if want_reactos:
        img = find_image(root, "PIL_REACTOS_IMAGE", ["reactos*.img", "*reactos*.img"])
        if img:
            boot_hd = img.suffix.lower() != ".iso"
            desc = "Boot ReactOS HDD in PIL (i686, 256 MB, NAT)" if boot_hd else "Boot ReactOS ISO in PIL (i686, 256 MB, NAT)"
            make_shortcut(root, "pil-reactos", "PIL ReactOS", desc, img, "686", 256, net, mouse=mouse, boot_hd=boot_hd)
            created += 1
        else:
            img = find_image(root, "PIL_REACTOS_IMAGE", ["*reactos*dev-*.iso", "reactos*.iso", "*reactos*.iso"])
            if img:
                make_shortcut(root, "pil-reactos", "PIL ReactOS", "Boot ReactOS ISO in PIL (i686, 256 MB, NAT)", img, "686", 256, net, mouse=mouse)
                created += 1
            elif args.reactos:
                raise SystemExit("No ReactOS image found in images/ (set PIL_REACTOS_IMAGE or pass --image).")

    if want_win95:
        conf = find_config(root, "PIL_WIN95_CONFIG", "win95.conf")
        if conf:
            make_config_shortcut(root, "pil-win95", "PIL Windows 95", "Boot Windows 95 in PIL (win95.conf, NAT)", conf, net, mouse=mouse)
            created += 1
        else:
            img = find_image(root, "PIL_WIN95_IMAGE", ["win95-install-ready.img", "win95-hd.img", "win95*.img", "*win95*.img"])
            if img:
                make_shortcut(root, "pil-win95", "PIL Windows 95", "Boot Windows 95 HDD in PIL (i686, 128 MB, NAT)", img, "686", 128, net, mouse=mouse, boot_hd=True)
                created += 1
            elif args.win95:
                raise SystemExit("No win95.conf or Windows 95 image found (set PIL_WIN95_CONFIG / PIL_WIN95_IMAGE or pass --image).")

    if created == 0:
        raise SystemExit("No matching OS images found in images/. Pass --image PATH to create a custom shortcut.")


if __name__ == "__main__":
    main()
