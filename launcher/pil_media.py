"""Self-contained media, icon, engine, and CP/M disk discovery for PIL Launcher."""
from __future__ import annotations

import os
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]


def find_engine(root: Path = ROOT) -> Path:
    """Locate the built `pil` engine binary or raise SystemExit with build advice."""
    executable = "pil.exe" if sys.platform == "win32" else "pil"
    explicit = os.environ.get("PILDOS_ENGINE")
    candidates = [Path(explicit).expanduser()] if explicit else [
        folder / executable for folder in (root, root / "target" / "release", root / "target" / "debug")
    ]
    for path in candidates:
        if path.is_file():
            return path
    raise SystemExit(
        f"No PIL engine in {root}.\nRun `cargo build --release --locked` first, then rerun."
    )


def find_image(root: Path, env_var: str, patterns: list[str]) -> Path | None:
    """Find a local guest disk/ISO image from an env override or `images/` patterns."""
    explicit = os.environ.get(env_var)
    if explicit:
        path = Path(explicit).expanduser()
        if not path.is_absolute():
            path = root / path
        return path if path.is_file() else None
    images_dir = root / "images"
    if not images_dir.is_dir():
        return None
    for pat in patterns:
        matches = sorted(images_dir.glob(pat))
        if matches:
            return matches[-1]
    return None


def find_config(root: Path, env_var: str, default_rel: str) -> Path | None:
    """Locate a guest `.conf` profile from an env override or root-relative default."""
    explicit = os.environ.get(env_var)
    if explicit:
        path = Path(explicit).expanduser()
        if not path.is_absolute():
            path = root / path
        return path if path.is_file() else None
    candidate = root / default_rel
    return candidate if candidate.is_file() else None


def has_mbr_boot_signature(path: Path) -> bool:
    """Return True if `path` starts with a 512-byte sector ending in 55h AAh."""
    try:
        with path.open("rb") as fh:
            mbr = fh.read(512)
        return len(mbr) == 512 and mbr[510:512] == b"\x55\xaa"
    except OSError:
        return False


def rel_path(root: Path, path: Path) -> str:
    """Return a POSIX-style path relative to `root` when possible."""
    try:
        return os.path.relpath(path, root).replace("\\", "/") if path.is_relative_to(root) else str(path)
    except ValueError:
        return str(path)


def icon_path(root: Path, stem: str, ext: str = "png") -> Path:
    """Return the path to a prepared launcher icon inside `launcher/icons/`."""
    return root / "launcher" / "icons" / f"{stem}.{ext}"


def cpm_executable_candidates(root: Path = ROOT) -> list[Path]:
    """Candidate paths for the built `pil_cpm` Z80/CP/M shell executable."""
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
        root / name,
    ]


def _has_disk_files(disk_dir: Path) -> bool:
    return disk_dir.is_dir() and any(p.is_file() for p in disk_dir.rglob("*"))


def resolve_disk_root(explicit: str | None, root: Path | None = None) -> Path:
    """Resolve the CP/M disk directory consistently across launcher and downloader."""
    base = Path(root) if root is not None else ROOT
    default_disk_root = base / "cpm_disks"
    raw = explicit or os.environ.get("PIL_CPM_DISK")
    if not raw:
        sibling = base.parent / "z80-cpm" / "disks"
        if not _has_disk_files(default_disk_root) and sibling.is_dir():
            return sibling
        return default_disk_root
    path = Path(raw).expanduser()
    return path if path.is_absolute() else (base / path)


def validate_cpm_setup(disk_root: Path, root: Path = ROOT) -> None:
    """Ensure `pil_cpm` exists and create the CP/M drive root folder if missing."""
    engines = cpm_executable_candidates(root)
    if not any(path.is_file() for path in engines):
        raise SystemExit(
            f"No pil_cpm executable found in {root}.\n"
            "Build it with: cargo build --release --locked -p pil-z80 --example pil_cpm\n"
            "Or set PIL_CPM_ENGINE to an existing executable."
        )
    if not disk_root.is_dir():
        disk_root.joinpath("A", "0").mkdir(parents=True, exist_ok=True)
