"""Translate launcher choices into a single fresh session, keeping profiles intact."""
import os
from contextlib import contextmanager
from dataclasses import dataclass
import hashlib
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import uuid
import zlib

import pil_media as boot


PROXY_FIELDS = [
    ("proxy", "Start browser proxy", "bool"),
    ("proxy_url", "Start URL", "text"),
    ("proxy_port", "TCP port", "text"),
]


DISK_MODE_AUTO = "Private copy (ask on exit)"
DISK_MODE_NORMAL = "Normal"
DISK_MODE_COW = "Copy-on-write (discard)"
DISK_MODE_PERSIST = "Persistent COW (.pilcow)"
DISK_MODE_PRIVATE = "Named session (from base)"
DISK_MODE_COPY = "Named session (copy .pilcow)"
NAMED_MODES = (DISK_MODE_PRIVATE, DISK_MODE_COPY)
DISK_MODES = (DISK_MODE_AUTO, DISK_MODE_COW, *NAMED_MODES, DISK_MODE_PERSIST, DISK_MODE_NORMAL)


def _digest(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for data in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(data)
    return digest.digest()


def _version(path):
    stat = path.stat()
    return stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns


@contextmanager
def _exclusive(path, mode="r+b"):
    """Use the same file locks as the emulator. Closing the handle releases them."""
    with path.open(mode) as stream:
        stream.seek(0)
        if os.name == "nt":
            import msvcrt
            msvcrt.locking(stream.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield stream


@dataclass(frozen=True)
class PrivateDisk:
    image: Path
    default: Path
    private: Path
    original: tuple
    previous: bytes | None

    @classmethod
    def prepare(cls, image, name):
        default = Path(str(image) + ".pilcow")
        private = Path(str(default) + ".sessions") / f"session-{name}.pilcow"
        if private.exists():
            raise ValueError(f"Session already exists: {private}")
        return cls(image, default, private, _version(image), _digest(default) if default.exists() else None)

    def promote(self):
        """Publish only a complete, closed journal. Keep the prior default as a backup."""
        backup = self.private.with_suffix(".previous.pilcow")
        # Serialize competing launcher updates, including when there was no default.
        with _exclusive(self.private.parent / "update.lock", "a+b"):
            if _version(self.image) != self.original:
                raise ValueError("The base image changed during this session.")
            if self.default.is_symlink() or self.private.is_symlink():
                raise ValueError("Cannot replace a linked journal.")
            with _exclusive(self.private) as stream:
                header = stream.read(48)
                if (len(header) != 48 or header[:8] != b"PILCOW01" or header[8:16] != bytes([1,0,0,0,1,0,0,0])
                        or zlib.crc32(header[:44]) != int.from_bytes(header[44:], "little")):
                    raise ValueError("Session journal is incomplete or was not closed cleanly.")
                length = int.from_bytes(header[16:24], "little")
                if not length or length % 512 or int.from_bytes(header[32:36], "little") != 512:
                    raise ValueError("Invalid journal disk geometry.")
                if self.image.suffix.lower() != ".vmdk" and length != self.original[2]:
                    raise ValueError("The journal size does not match the disk image.")
                sectors = length // 512
                for record in iter(lambda: stream.read(524), b""):
                    if (len(record) != 524 or int.from_bytes(record[:8], "little") >= sectors
                            or zlib.crc32(record[:520]) != int.from_bytes(record[520:], "little")):
                        raise ValueError("Session journal contains an incomplete or invalid sector.")
            if self.previous is None:
                if self.default.exists():
                    raise ValueError("Another session created the default. Your private copy was kept.")
                # A non-launcher writer may create the default after the check.
                # Windows rename is no-clobber. POSIX rename would replace it.
                if os.name == "nt":
                    self.private.rename(self.default)
                else:
                    os.link(self.private, self.default)
                    self.private.unlink()
                return None
            with _exclusive(self.default) as stream:
                digest = hashlib.sha256()
                for data in iter(lambda: stream.read(1024 * 1024), b""):
                    digest.update(data)
                if digest.digest() != self.previous:
                    raise ValueError("Another session changed the default. Your private copy was kept.")
                stream.seek(0)
                with backup.open("xb") as out:
                    shutil.copyfileobj(stream, out)
                    out.flush()
                    os.fsync(out.fileno())
            os.replace(self.private, self.default)
            return backup


def automatic_session(args, root):
    """Prepare a fresh set of writable journals, one per fixed disk."""
    if "--load-state" in args or "--cow" in args or "--cow-session" in args:
        return args, ()
    images = [root / args[args.index(flag) + 1] for flag in ("--boot-hd", "--hd-image") if flag in args]
    if "--config" in args:
        profile = root / args[args.index("--config") + 1]
        local = read_settings(profile)
        if local.get("cow_session") or local.get("cow", "").lower() in ("true", "1"):
            return args, ()
        if "--boot-hd" not in args and "--boot" not in args and local.get("boot_hd"):
            images.append(profile.parent / local["boot_hd"])
    if not images:
        return args, ()
    name = "run-" + uuid.uuid4().hex[:16]
    disks = tuple(PrivateDisk.prepare(image, name) for image in images)
    return (*args, "--cow-session", name, "--cow-copy"), disks


def _is_vmdk(value):
    return bool(value) and Path(value).suffix.lower() == ".vmdk"


def proxy_command(values, root):
    """Pass the URL as one argument even when it contains spaces or shell characters."""
    if not values.get("proxy"):
        return None
    if not values.get("net"):
        raise ValueError("Enable Networking on the Hardware tab to use the browser proxy.")
    path = root / "programs" / "local_browser" / "host_browser.py"
    port = values["proxy_port"].strip()
    if not port.isdecimal() or not 1 <= int(port) <= 65535:
        raise ValueError("Local proxy port must be between 1 and 65535.")
    url = values["proxy_url"].strip() or "about:blank"
    binary = "pil-browser.exe" if os.name == "nt" else "pil-browser"
    native = path.parent / "native" / "target" / "release" / binary
    if native.is_file() and os.environ.get("PIL_BROWSER_PYTHON") != "1":
        return (str(native), "--port", port, "--url", url), int(port), root
    if not path.is_file():
        raise ValueError("Build pil-browser or install programs/local_browser/host_browser.py")
    python = Path(sys.executable)
    if python.name.lower() == "pythonw.exe":
        python = python.with_name("python.exe")
    return (str(python), str(path), "--port", port, "--url", url), int(port), root


def listening(port):
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=0.1):
            return True
    except OSError:
        return False


def start_proxy(spec, processes):
    args, port, folder = spec
    process = processes.get(port)
    if process is not None and process.poll() is None:
        if process.args != args:
            raise ValueError("That proxy is already running with another URL. Close it or choose another port.")
        return process
    if listening(port):
        raise ValueError("This port is in use. Choose another port or uncheck proxy startup to use an existing server.")
    flags = subprocess.CREATE_NEW_CONSOLE if os.name == "nt" else 0
    process = subprocess.Popen(args, cwd=folder, creationflags=flags)
    processes[port] = process
    return process


def fields(name):
    """Key, label and input type or list of choices."""
    if name == "CP/M":
        return [("disk", "Disk directory", "folder"), ("backspace", "Backspace", ("del", "bs"))]
    if name == "Retro":
        return [("catalog", "Catalog TSV", "file"), ("shell", "Shell program", "program")]
    if name == "Disk images":
        return [("shell", "Shell program", "program"), ("image", "Image or disk set", "file")]
    common = [
        ("ram", "RAM (MiB)", "text"), ("cpu", "CPU", ("", "386", "486dx", "586", "686")),
        ("fpu", "FPU", ("", "none", "80387")), ("mhz", "Speed (MHz or max)", "text"),
        ("mouse", "Mouse", "bool"), ("net", "Networking", "bool"),
    ]
    if name == "DOS":
        return common + [("program", "DOS program", "program"), ("args", "Arguments", "text"),
                         ("ansi", "ANSI driver", "bool")] + [
            (key, f"Drive {key.upper()}", "drive") for key in "abcde"] + PROXY_FIELDS
    return common + [
        ("disk_mode", "Disk writes", DISK_MODES),
        ("cow_session", "Session name", "text"),
        ("separate_terminal", "Separate terminal", "bool"),
        ("guest_keymap", "Paste layout", ("us", "uk", "fi")),
        ("rtc_year", "RTC year", "text"), ("mode", "Boot from", ("Hard disk", "Floppy or ISO")),
        ("boot", "Boot image", "file"), ("hd_image", "Additional hard disk", "file"),
        ("hd_folder", "Shared folder", "folder"), ("cdrom", "CD-ROM", "file"),
        ("floppy", "Swap floppy", "file"),
    ] + PROXY_FIELDS


def read_settings(path):
    if not path.is_file():
        return {}
    settings = {}
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        line = line.strip().removeprefix("#@").strip()
        if not line or line.startswith(("#", ";")):
            continue
        key, sep, value = line.partition("=")
        if not sep:
            raise ValueError(f"Expected KEY=VALUE in {path.name}")
        key = key.strip().lower().replace("-", "_").rstrip(":")
        settings["ram" if key == "ram_mb" else key] = value.strip()
    return settings


def defaults(card, root):
    args = card.command
    if card.name == "CP/M":
        return dict(disk=args[2], backspace=args[4])
    if card.name == "Retro":
        folder = root / "images" / "retro"
        catalog = os.getenv("PIL_RETRO_CATALOG") or next(
            (boot.rel_path(root, p) for p in [folder / "catalog.tsv", *sorted(folder.glob("*/catalog.tsv"))]
             if p.is_file()), "")
        return dict(catalog=catalog, shell=card.shell)
    if card.name == "Disk images":
        return dict(shell=args[2], image="")

    def option(flag, fallback=""):
        return args[args.index(flag) + 1] if flag in args else fallback

    dos = card.name == "DOS"
    explicit = option("--config")
    profile = root / (explicit or os.getenv("PILDOS_CONFIG") or "pildos.conf")
    shared = root / (os.getenv("PIL_CONFIG") or profile.with_name("pil.conf"))
    values = read_settings(shared) if shared != profile else {}
    local = read_settings(profile)
    values.update(local)
    for key in ("cpu", "ram", "fpu", "rtc_year"):
        values[key] = option("--" + key.replace("_", "-"), values.get(key, ""))
    values["ram"] = re.sub(r"(?i)\s*m(ib|b)?$", "", values["ram"] or "16")
    for key in ("mouse", "net", "cow", "cow_persist", "cow_copy", "separate_terminal", "ansi"):
        values[key] = "--" + key.replace("_", "-") in args or str(values.get(key, "")).lower() in ("true", "1")

    def media(key):
        value = local.get(key, "")
        return boot.rel_path(root, profile.parent / value) if value else ""

    values.update(proxy=False, proxy_url="about:blank", proxy_port="8765")
    if dos:
        for key in ("program", *"abcde", "diskset_a", "diskset_b"):
            values[key] = media(key)
        return values
    hd = option("--boot-hd") or (media("boot_hd") if explicit else "")
    folder = media("d") if explicit else ""
    if values.get("cow_session"):
        disk_mode = DISK_MODE_COPY if values["cow_copy"] else DISK_MODE_PRIVATE
    elif values["cow"]:
        disk_mode = DISK_MODE_COW
    elif hd or option("--hd-image") or not args:
        disk_mode = DISK_MODE_AUTO
    else:
        disk_mode = DISK_MODE_NORMAL
    values.update(mode="Hard disk" if hd or (not args and card.name in ("Windows 95", "Windows 98")) else "Floppy or ISO",
                  boot=hd or option("--boot"), hd_image=option("--hd-image"),
                  hd_folder=folder if folder and (root / folder).is_dir() else "",
                  cdrom=media("cdrom") if explicit else "", floppy="",
                  guest_keymap=values.get("guest_keymap", "us"),
                  disk_mode=disk_mode)
    if not args and card.name == "MCC Linux 1.0":
        values.update(boot="images/mcc-1.0/nocdboot", hd_image="images/mcc-1.0/hd40.img",
                      rtc_year="1994", fpu="80387")
    return values


def command(card, values, root):
    """Return argv and optional temporary profile text. Paths in the form are root-relative."""
    v = {k: x.strip() if isinstance(x, str) else x for k, x in values.items()}
    if any(any(c in str(x) for c in "\r\n\0") for x in v.values()):
        raise ValueError("Use one line per setting.")

    def path(key, *, folder=False, required=False):
        value = v.get(key, "")
        if not value and not required:
            return ""
        outer, sep, inner = value.partition("::")
        p = root / outer
        if not value or not (p.is_dir() if folder else p.is_file()):
            raise ValueError(f"Choose an existing {'folder' if folder else 'file'} for {key}.")
        return str(p) + sep + inner

    if card.name == "CP/M":
        return (card.command[0], "--disk", path("disk", folder=True, required=True),
                "--backspace", v["backspace"]), ""
    engine = str(boot.find_engine(root).resolve())
    if card.name == "Retro":
        return (engine, "--dos-catalog", path("shell", required=True), path("catalog", required=True)), ""
    if card.name == "Disk images":
        args = [engine, "--dos-media", path("shell", required=True)]
        if v["image"]:
            args.append(path("image"))
        return tuple(args), ""

    if not v["ram"].isascii() or not v["ram"].isdigit() or not 2 <= int(v["ram"]) <= 1024:
        raise ValueError("RAM must be a whole number from 2 to 1024 MiB.")
    if v.get("mhz") and v["mhz"].lower() not in ("max", "full", "unlimited", "0"):
        try:
            speed = float(v["mhz"])
        except ValueError:
            speed = 0
        if not 0.1 <= speed <= 1000:
            raise ValueError("Use max or a speed from 0.1 to 1000 MHz.")
    keys = "cpu ram fpu mhz mouse net ansi country guest_keymap speaker_volume utc_offset host_pointer forms_model"
    profile = {key: v[key] for key in keys.split() if v.get(key) != "" and key in v}
    args = [engine, "--dos-console", "--window"]
    if card.name == "DOS":
        profile.update(program=path("program", required=True), args=v.get("args", ""))
        for key in "abcde":
            if v.get(key):
                profile[key] = path(key, folder=(root / v[key]).is_dir())
            elif v.get("diskset_" + key):
                profile["diskset_" + key] = path("diskset_" + key)
        if v.get("own_programs"):
            profile["own_programs"] = v["own_programs"]
    else:
        hd = v["mode"] == "Hard disk"
        if v["hd_folder"] and hd == bool(v["hd_image"]):
            raise ValueError("A shared folder requires exactly one fixed disk.")
        if hd and v["floppy"]:
            raise ValueError("A swap floppy requires a floppy boot image.")
        args.extend(["--boot-hd" if hd else "--boot", path("boot", required=True)])
        for key in ("hd_image", "hd_folder", "cdrom", "floppy"):
            if v[key]:
                args.extend(["--" + key.replace("_", "-"), path(key, folder=key == "hd_folder")])
        if v["rtc_year"]:
            if not v["rtc_year"].isdigit() or not 1980 <= int(v["rtc_year"]) <= 2099:
                raise ValueError("RTC year must be from 1980 to 2099.")
            args.extend(["--rtc-year", v["rtc_year"]])
        is_vmdk = _is_vmdk(v.get("boot", "")) or _is_vmdk(v.get("hd_image", ""))
        disk_mode = v.get("disk_mode")
        if not disk_mode:
            if v.get("cow_persist"):
                disk_mode = DISK_MODE_PERSIST
            elif v.get("cow"):
                disk_mode = DISK_MODE_COW
            elif is_vmdk:
                disk_mode = DISK_MODE_PERSIST
            else:
                disk_mode = DISK_MODE_NORMAL
        if disk_mode not in DISK_MODES:
            raise ValueError(f"Unsupported disk write mode: {disk_mode}")
        if disk_mode == DISK_MODE_NORMAL and is_vmdk:
            raise ValueError(
                "Sparse VMDK images are read-only; choose Persistent COW (.pilcow) or Copy-on-write (discard)."
            )
        if disk_mode in NAMED_MODES:
            name = v.get("cow_session", "")
            if not re.fullmatch(r"[a-zA-Z0-9_-]{1,48}", name):
                raise ValueError("Enter a session name using 1–48 letters (A-Z), digits, underscores or hyphens.")
            if not hd and not v["hd_image"]:
                raise ValueError("A named session requires a fixed disk image.")
            profile["cow_session"] = name
            profile["cow_copy"] = disk_mode == DISK_MODE_COPY
        if disk_mode == DISK_MODE_PERSIST or disk_mode in NAMED_MODES:
            args.append("--cow-persist")
        elif disk_mode == DISK_MODE_COW:
            args.append("--cow")
    return tuple(args), "".join(f"{key}={str(value).lower() if isinstance(value, bool) else value}\n"
                                for key, value in profile.items())
