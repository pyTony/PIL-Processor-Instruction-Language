"""Read only PILSTAT1 media metadata. PIL validates and restores machine state."""
from dataclasses import dataclass
from datetime import datetime
import os
from pathlib import Path
import sqlite3
import struct
import time

SLOTS = ("Floppy A", "Floppy B", "HD0", "HD1", "CD-ROM")
DATABASE = Path(os.environ.get("LOCALAPPDATA") or Path.home() / ".config") / "PIL" / "media.sqlite"


@dataclass(frozen=True)
class Disk:
    slot: int
    kind: int
    name: str
    size: int
    fingerprint: int

    @property
    def flag(self):
        if self.kind == 1:
            return "--hd-folder"
        return (None, None, "--boot-hd", "--hd-image", "--cdrom")[self.slot]

    def valid(self, path):
        return path.is_dir() if self.kind == 1 else path.is_file()


@dataclass(frozen=True)
class Snapshot:
    path: Path
    disks: tuple
    network: bool
    ram: int
    mtime: float = 0.0


def format_age(seconds):
    seconds = max(0.0, seconds)
    if seconds < 60:
        return "just now"
    if seconds < 3600:
        return f"{int(seconds // 60)}m ago"
    if seconds < 86400:
        return f"{int(seconds // 3600)}h ago"
    if seconds < 7 * 86400:
        return f"{int(seconds // 86400)}d ago"
    return f"{int(seconds // (7 * 86400))}w ago"


def format_saved_time(mtime, now=None):
    if mtime <= 0:
        return ""
    stamp = datetime.fromtimestamp(mtime).strftime("%Y-%m-%d %H:%M")
    now_ts = time.time() if now is None else now
    if now_ts < mtime:
        return stamp
    return f"{stamp} ({format_age(now_ts - mtime)})"


def picker_label(state, rel_path, now=None):
    saved = format_saved_time(state.mtime, now)
    return f"{rel_path}  —  {saved}" if saved else rel_path


def read(path):
    with path.open("rb") as stream:
        def unpack(fmt):
            size = struct.calcsize("<" + fmt)
            data = stream.read(size)
            if len(data) != size:
                raise ValueError("Incomplete snapshot header")
            return struct.unpack("<" + fmt, data)

        def boolean():
            value, = unpack("B")
            if value > 1:
                raise ValueError("Invalid snapshot flag")
            return bool(value)

        magic, version = unpack("8sI")
        if magic != b"PILSTAT1" or version != 1:
            raise ValueError("Unsupported snapshot format")
        network = boolean()
        ram, count = unpack("QI")
        if not 0 < ram <= 2**31 or count > 5:
            raise ValueError("Invalid RAM or disk count")
        disks = {}
        for _ in range(count):
            slot, kind, length = unpack("BBQ")
            if slot in disks or slot >= 5 or kind > 2:
                raise ValueError("Invalid or duplicate disk")
            if kind == 2:
                if slot > 1 or length > 8 << 20:
                    raise ValueError("Invalid embedded floppy")
                stream.seek(length, 1)
                name = ""
            else:
                if length > 4096 or (kind == 1 and slot not in (2, 3)):
                    raise ValueError("Invalid media record")
                name = stream.read(length).decode("utf-8")
                if "\0" in name:
                    raise ValueError("Invalid media path")
            size, fingerprint = unpack("QQ16x")
            if boolean():
                unpack("9x")
            if boolean():
                sectors, = unpack("I")
                if slot not in (2, 3) or sectors > min(262144, size // 512):
                    raise ValueError("Invalid disk overlay")
                stream.seek(sectors * 520, 1)
            disks[slot] = Disk(slot, kind, name, size, fingerprint)
        if not stream.read(1):
            raise ValueError("Missing machine state")
        return Snapshot(path.resolve(), tuple(disks.values()), network, ram, path.stat().st_mtime)


def discover(root):
    paths = set(root.glob("*.pilstate"))
    for folder in ("images", "snapshots"):
        paths.update((root / folder).rglob("*.pilstate"))
    states, errors = [], []
    for path in sorted(paths):
        try:
            states.append(read(path))
        except (ValueError, OSError) as exc:
            errors.append(f"{path.name} — {exc}")
    states.sort(key=lambda s: (-s.mtime, str(s.path)))
    return states, errors


def profile(path):
    values = {}
    if path and path.suffix.lower() == ".conf":
        try:
            for line in path.read_text(encoding="utf-8-sig").splitlines():
                key, sep, value = line.partition("=")
                if sep and key.strip().lower() in ("boot_hd", "d", "cdrom", "load_state"):
                    values[key.strip().lower()] = (path.parent / value.strip()).resolve()
        except (OSError, UnicodeError):
            pass
    return values


def matches(state, source):
    config = profile(source)
    boot = config.get("boot_hd", source)
    return (state.path == config.get("load_state") or state.path.stem == boot.stem or
            any(d.slot == 2 and d.name and Path(d.name).name == boot.name for d in state.disks))


def thumbnail_path(state_path):
    """Return companion thumbnail (.pilstate.ppm or .pilstate.png) if present."""
    p = Path(state_path)
    for ext in (".ppm", ".png"):
        candidate = p.with_name(p.name + ext)
        if candidate.is_file():
            return candidate
    return None


def remember(state, disk, path, database=DATABASE):
    database.parent.mkdir(parents=True, exist_ok=True)
    with sqlite3.connect(database) as db:
        db.execute("CREATE TABLE IF NOT EXISTS media (state TEXT, slot INTEGER, identity TEXT, "
                   "path TEXT, PRIMARY KEY(state, slot))")
        db.execute("INSERT OR REPLACE INTO media VALUES (?,?,?,?)",
                   (str(state.path), disk.slot, str(disk.fingerprint), str(path.resolve())))
    db.close()


def assignments(state, root, source=None, database=DATABASE):
    saved = {}
    if database.exists():
        with sqlite3.connect(database) as db:
            for slot, identity, path in db.execute(
                    "SELECT slot, identity, path FROM media WHERE state=?", (str(state.path),)):
                saved[slot, identity] = Path(path)
        db.close()
    config = profile(source)
    paths = {}
    for disk in state.disks:
        if disk.kind == 2:
            continue
        candidates = []
        if disk.flag:
            candidates.append(saved.get((disk.slot, str(disk.fingerprint))))
        if disk.name and not any(c in disk.name for c in ":\\"):
            parts = Path(disk.name).parts
            if parts and parts[0] == ".." and len(parts) > 1 and ".." not in parts[1:]:
                parent_base = state.path.parent.parent.resolve()
                candidate = (state.path.parent / disk.name).resolve()
                if candidate.is_relative_to(parent_base) and candidate != parent_base:
                    candidates.append(candidate)
            elif ".." not in parts:
                bases = [state.path.parent]
                if disk.kind == 1:
                    bases.append(root)
                for base in bases:
                    candidate = (base / disk.name).resolve()
                    if candidate.is_relative_to(base.resolve()):
                        candidates.append(candidate)
        if disk.flag and not disk.name:
            key = "d" if disk.kind == 1 else {2: "boot_hd", 4: "cdrom"}.get(disk.slot)
            candidates.append(config.get(key))
        paths[disk.slot] = next((p for p in candidates if p and disk.valid(p)), None)
    return paths


def command(engine, state, paths, *, force=False):
    if read(state.path) != state:
        raise ValueError("Snapshot changed. Refresh the library first.")
    args = [str(engine), "--dos-console", "--window", "--load-state", str(state.path), "--cow", "--mouse"]
    if state.network:
        args.append("--net")
    if force:
        args.append("--force-load-state")
    for disk in state.disks:
        if disk.kind == 2:
            continue
        path = paths.get(disk.slot)
        if not path or not disk.valid(path):
            raise ValueError(f"Reconnect {SLOTS[disk.slot]} before resuming.")
        if disk.flag:
            args.extend((disk.flag, str(path)))
    return tuple(args)


def snapshot_path_from_command(command):
    """Return the `--load-state` Path from a launch command, or None."""
    try:
        idx = command.index("--load-state")
    except ValueError:
        return None
    if idx + 1 >= len(command):
        return None
    return Path(command[idx + 1])


def command_without_folder_drive(command, empty_dir):
    """Replace `--hd-folder <dir>` with an empty temp dir, keeping geometry flags."""
    try:
        idx = command.index("--hd-folder")
    except ValueError:
        return None
    if idx + 1 >= len(command):
        return None
    updated = list(command)
    updated[idx + 1] = str(empty_dir)
    return tuple(updated)


def command_without_cdrom(command):
    """Remove `--cdrom <path>` from a resume command, or return None if absent."""
    try:
        idx = command.index("--cdrom")
    except ValueError:
        return None
    if idx + 1 >= len(command):
        return None
    return tuple(command[:idx]) + tuple(command[idx + 2:])


def remove_snapshot(path, database=DATABASE):
    """Delete a `.pilstate` file, its thumbnail(s), and saved media mappings."""
    target = Path(path)
    if target.suffix.lower() != ".pilstate" or not target.is_file():
        raise ValueError("Only an existing .pilstate snapshot file can be removed.")
    resolved = target.resolve()
    removed = []
    for candidate in (
        resolved,
        resolved.with_name(resolved.name + ".ppm"),
        resolved.with_name(resolved.name + ".png"),
    ):
        if candidate.is_file():
            candidate.unlink()
            removed.append(candidate)
    if database.exists():
        db = sqlite3.connect(database)
        try:
            db.execute("DELETE FROM media WHERE state=?", (str(resolved),))
            db.commit()
        except sqlite3.OperationalError:
            pass
        finally:
            db.close()
    return removed


def is_load_failure(command, detail):
    """Return True when a `--load-state` run failed before finishing state load."""
    if snapshot_path_from_command(command) is None:
        return False
    return "loaded state from " not in (detail or "").casefold()


def classify_resume_failure(command, detail):
    """Classify a failed `--load-state` resume into safe recovery actions."""
    snap = snapshot_path_from_command(command)
    if snap is None:
        return {
            "can_force": False,
            "can_drop_folder": False,
            "can_drop_cdrom": False,
            "can_remove_snapshot": False,
        }
    lower = (detail or "").casefold()
    can_force = (
        "contents changed since save" in lower
        and "--cow" in command
        and "--force-load-state" not in command
    )
    can_drop_folder = False
    if "--hd-folder" in command:
        idx = command.index("--hd-folder")
        if idx + 1 < len(command):
            folder_name = Path(command[idx + 1]).name.casefold()
            markers = ("no longer fit", "--hd-folder", "folder", "cylinder", "hd1", "does not fit")
            can_drop_folder = any(m in lower for m in markers) or bool(folder_name and folder_name in lower)
    can_drop_cdrom = False
    if "--cdrom" in command:
        idx = command.index("--cdrom")
        if idx + 1 < len(command):
            cd_name = Path(command[idx + 1]).name.casefold()
            markers = ("cd-rom", "cdrom", ".iso", "0xe0")
            can_drop_cdrom = any(m in lower for m in markers) or bool(cd_name and cd_name in lower)
    can_remove_snapshot = snap.suffix.lower() == ".pilstate" and snap.is_file()
    return {
        "can_force": can_force,
        "can_drop_folder": can_drop_folder,
        "can_drop_cdrom": can_drop_cdrom,
        "can_remove_snapshot": can_remove_snapshot,
    }
