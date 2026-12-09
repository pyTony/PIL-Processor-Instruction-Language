#!/usr/bin/env python3
"""Clean stale PIL build artifacts, sync dine libraries, and manage PATH.

Keeps the current release `pil` executable and `dine` shared library aligned
across the checkout, removes historic temporary directories and stale build
caches, and optionally puts `target/release` on the user's PATH.
"""
from __future__ import annotations

import argparse
import ctypes
import hashlib
import importlib.util
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
_STARTUP_SPEC = importlib.util.spec_from_file_location(
    "pil_runtime_startup", Path(__file__).with_name("runtime_startup.py")
)
runtime_startup = importlib.util.module_from_spec(_STARTUP_SPEC)
assert _STARTUP_SPEC.loader is not None
_STARTUP_SPEC.loader.exec_module(runtime_startup)

TARGET_KEEP_DIRS = frozenset({
    "release",
    "debug",
    "external-tests",
    "native-applications",
    "runtime-checks",
    "pil-build-in-progress",
})
TARGET_KEEP_FILES = frozenset({".rustc_info.json", "CACHEDIR.TAG"})
TARGET_AGED_DIRS = ("host-cpu-oracle", "backend-comparison")
COMPILED_STALE_DIRS = frozenset({".cargo-target", ".builds", "shadow", "backups"})
HASHED_DEP_STEM_RE = re.compile(r"^(?:pil|pil_cpu|pil_bios|pil_pc)-[0-9a-f]+$", re.I)


def platform_names() -> tuple[str, str, str, str, tuple[str, ...]]:
    """Return (exe_ext, exe_name, lib_name, other_exe, other_libs)."""
    exe_ext = ".exe" if os.name == "nt" else ""
    exe_name = "pil" + exe_ext
    if os.name == "nt":
        lib_name = "dine.dll"
        other_exe = "pil"
    elif sys.platform == "darwin":
        lib_name = "libdine.dylib"
        other_exe = "pil" + ".exe"
    else:
        lib_name = "libdine.so"
        other_exe = "pil" + ".exe"
    all_libs = ("dine.dll", "libdine.so", "libdine.dylib")
    other_libs = tuple(name for name in all_libs if name != lib_name)
    return exe_ext, exe_name, lib_name, other_exe, other_libs


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while chunk := handle.read(65536):
            digest.update(chunk)
    return digest.hexdigest()


def git_tracked_posix(root: Path) -> set[str]:
    """Return resolved POSIX paths for all files tracked by git in `root`."""
    if not (root / ".git").exists():
        return set()
    try:
        output = subprocess.check_output(
            ["git", "ls-files", "-z"], cwd=root, stderr=subprocess.DEVNULL
        )
    except (OSError, subprocess.CalledProcessError):
        return set()
    tracked: set[str] = set()
    for raw in output.split(b"\0"):
        if raw:
            rel = raw.decode("utf-8", errors="replace")
            tracked.add((root / rel).resolve().as_posix())
    return tracked


def is_tracked_path(path: Path, tracked_posix: set[str]) -> bool:
    """True if `path` is a tracked file or contains any tracked file."""
    if not tracked_posix:
        return False
    resolved = path.resolve().as_posix()
    if resolved in tracked_posix:
        return True
    prefix = resolved.rstrip("/") + "/"
    return any(item.startswith(prefix) for item in tracked_posix)


def measure_bytes(path: Path) -> int:
    """Return total byte size of `path` without following symlinks."""
    if path.is_symlink() or path.is_file():
        try:
            return path.lstat().st_size
        except OSError:
            return 0
    if not path.is_dir():
        return 0
    total = 0
    for dirpath, _dirnames, filenames in os.walk(path, followlinks=False):
        for fname in filenames:
            fp = Path(dirpath) / fname
            try:
                total += fp.lstat().st_size
            except OSError:
                pass
    return total


def format_bytes(num_bytes: int) -> str:
    value = float(num_bytes)
    for unit in ("B", "KB", "MB", "GB"):
        if value < 1024.0 or unit == "GB":
            return f"{value:.2f} {unit}" if unit != "B" else f"{int(value)} B"
        value /= 1024.0
    return f"{value:.2f} GB"


def remove_path(
    path: Path,
    root: Path,
    *,
    dry_run: bool,
    tracked_posix: set[str],
    warnings: list[str],
    actions: list[str],
    reason: str,
) -> int:
    """Safely remove an untracked file or directory, returning reclaimed bytes."""
    if not path.exists() and not path.is_symlink():
        return 0
    try:
        rel = path.resolve().relative_to(root.resolve()).as_posix()
    except ValueError:
        rel = str(path)
    if is_tracked_path(path, tracked_posix):
        warnings.append(f"Skipped git-tracked path: {rel}")
        return 0
    size = measure_bytes(path)
    tag = "[dry-run] remove" if dry_run else "Removed"
    if dry_run:
        actions.append(f"{tag} {rel} ({format_bytes(size)}) [{reason}]")
        return size
    try:
        if path.is_symlink() or path.is_file():
            path.unlink()
        elif path.is_dir():
            shutil.rmtree(path)
        actions.append(f"{tag} {rel} ({format_bytes(size)}) [{reason}]")
        return size
    except OSError as error:
        warnings.append(f"Could not remove {rel}: {error}")
        return 0


def list_registered_worktrees(root: Path) -> list[Path]:
    """Return paths of registered git worktrees for `root`."""
    if not (root / ".git").exists():
        return []
    try:
        text = subprocess.check_output(
            ["git", "worktree", "list", "--porcelain"],
            cwd=root,
            stderr=subprocess.DEVNULL,
            text=True,
        )
    except (OSError, subprocess.CalledProcessError):
        return []
    worktrees: list[Path] = []
    for line in text.splitlines():
        if line.startswith("worktree "):
            worktrees.append(Path(line[len("worktree "):].strip()))
    return worktrees


def clean_worktrees(
    root: Path,
    *,
    dry_run: bool,
    tracked_posix: set[str],
    warnings: list[str],
    actions: list[str],
) -> int:
    """Remove historic git worktrees and orphan leftovers under target/worktrees."""
    worktrees_dir = root / "target" / "worktrees"
    if not worktrees_dir.is_dir():
        return 0
    reclaimed = 0
    wt_root = worktrees_dir.resolve()
    registered_inside = [
        wt for wt in list_registered_worktrees(root)
        if wt.resolve().is_relative_to(wt_root) and wt.resolve() != wt_root
    ]
    kept_registered: set[Path] = set()
    for wt in registered_inside:
        rel = wt.resolve().relative_to(root.resolve()).as_posix()
        size = measure_bytes(wt)
        if dry_run:
            actions.append(f"[dry-run] git worktree remove {rel} ({format_bytes(size)})")
            reclaimed += size
            continue
        result = subprocess.run(
            ["git", "worktree", "remove", str(wt)],
            cwd=root,
            capture_output=True,
            text=True,
        )
        if result.returncode == 0:
            actions.append(f"Removed worktree {rel} ({format_bytes(size)})")
            reclaimed += size
        else:
            msg = (result.stderr or result.stdout or "").strip()
            warnings.append(f"Kept worktree {rel} (not clean/removable): {msg}")
            kept_registered.add(wt.resolve())
    if registered_inside and not dry_run:
        subprocess.run(
            ["git", "worktree", "prune"],
            cwd=root,
            capture_output=True,
            text=True,
        )
    if worktrees_dir.is_dir():
        for entry in sorted(worktrees_dir.iterdir()):
            resolved = entry.resolve()
            if resolved in kept_registered or (
                dry_run and any(resolved == wt.resolve() for wt in registered_inside)
            ):
                continue
            reclaimed += remove_path(
                entry, root, dry_run=dry_run, tracked_posix=tracked_posix,
                warnings=warnings, actions=actions, reason="orphan worktree entry",
            )
        if not kept_registered and not dry_run:
            try:
                if worktrees_dir.is_dir() and not any(worktrees_dir.iterdir()):
                    worktrees_dir.rmdir()
                    actions.append("Removed empty target/worktrees")
            except OSError as error:
                warnings.append(f"Could not remove target/worktrees: {error}")
        elif dry_run and not kept_registered:
            actions.append("[dry-run] remove empty target/worktrees")
    return reclaimed


def clean_root_historic(
    root: Path,
    *,
    dry_run: bool,
    tracked_posix: set[str],
    warnings: list[str],
    actions: list[str],
) -> int:
    reclaimed = 0
    shadow = root / "shadow"
    if shadow.exists() or shadow.is_symlink():
        reclaimed += remove_path(
            shadow, root, dry_run=dry_run, tracked_posix=tracked_posix,
            warnings=warnings, actions=actions, reason="historic shadow folder",
        )
    for entry in sorted(root.iterdir()):
        if entry.is_dir() and entry.name.startswith(".pil-patch-"):
            reclaimed += remove_path(
                entry, root, dry_run=dry_run, tracked_posix=tracked_posix,
                warnings=warnings, actions=actions, reason="historic patch checkpoint",
            )
    return reclaimed


def clean_target_toplevel(
    root: Path,
    *,
    cutoff: float,
    dry_run: bool,
    tracked_posix: set[str],
    warnings: list[str],
    actions: list[str],
) -> int:
    target = root / "target"
    if not target.is_dir():
        return 0
    reclaimed = 0
    for entry in sorted(target.iterdir()):
        if entry.name == "worktrees":
            continue
        if entry.name in TARGET_AGED_DIRS and entry.is_dir():
            kept_children = 0
            for child in sorted(entry.iterdir()):
                try:
                    mtime = child.lstat().st_mtime
                except OSError:
                    kept_children += 1
                    continue
                if mtime < cutoff:
                    removed = remove_path(
                        child, root, dry_run=dry_run, tracked_posix=tracked_posix,
                        warnings=warnings, actions=actions, reason="stale test run",
                    )
                    if removed == 0 and (child.exists() or child.is_symlink()):
                        kept_children += 1
                    reclaimed += removed
                else:
                    kept_children += 1
            if kept_children == 0:
                if dry_run:
                    actions.append(f"[dry-run] remove empty target/{entry.name}")
                else:
                    try:
                        if not any(entry.iterdir()):
                            entry.rmdir()
                            actions.append(f"Removed empty target/{entry.name}")
                    except OSError:
                        pass
            continue
        if entry.is_dir() and not entry.is_symlink():
            if entry.name not in TARGET_KEEP_DIRS:
                reclaimed += remove_path(
                    entry, root, dry_run=dry_run, tracked_posix=tracked_posix,
                    warnings=warnings, actions=actions, reason="historic target folder",
                )
        else:
            if entry.name not in TARGET_KEEP_FILES:
                reclaimed += remove_path(
                    entry, root, dry_run=dry_run, tracked_posix=tracked_posix,
                    warnings=warnings, actions=actions, reason="stale target file",
                )
    return reclaimed


def prune_deps_dir(
    deps_dir: Path,
    root: Path,
    *,
    exe_ext: str,
    other_libs: tuple[str, ...],
    ref_mtime: float,
    dry_run: bool,
    tracked_posix: set[str],
    warnings: list[str],
    actions: list[str],
) -> int:
    if not deps_dir.is_dir():
        return 0
    reclaimed = 0
    for other_lib in other_libs:
        candidate = deps_dir / other_lib
        if candidate.exists() or candidate.is_symlink():
            reclaimed += remove_path(
                candidate, root, dry_run=dry_run, tracked_posix=tracked_posix,
                warnings=warnings, actions=actions, reason="cross-OS shared library",
            )
    for entry in sorted(deps_dir.iterdir()):
        if not entry.is_file():
            continue
        if exe_ext:
            if not entry.name.lower().endswith(exe_ext):
                continue
            stem = entry.name[: -len(exe_ext)]
        else:
            if entry.suffix:
                continue
            stem = entry.name
        if not HASHED_DEP_STEM_RE.match(stem):
            continue
        try:
            if entry.lstat().st_mtime >= ref_mtime:
                continue
        except OSError:
            continue
        reclaimed += remove_path(
            entry, root, dry_run=dry_run, tracked_posix=tracked_posix,
            warnings=warnings, actions=actions, reason="stale hashed binary",
        )
        for aux_ext in (".pdb", ".d"):
            aux = deps_dir / (stem + aux_ext)
            if aux.exists() or aux.is_symlink():
                reclaimed += remove_path(
                    aux, root, dry_run=dry_run, tracked_posix=tracked_posix,
                    warnings=warnings, actions=actions, reason="stale binary metadata",
                )
    return reclaimed


def clean_release_and_debug(
    root: Path,
    *,
    cutoff: float,
    dry_run: bool,
    tracked_posix: set[str],
    warnings: list[str],
    actions: list[str],
) -> int:
    exe_ext, exe_name, _lib_name, other_exe, other_libs = platform_names()
    has_build_rs = (root / "build.rs").is_file()
    reclaimed = 0

    release_dir = root / "target" / "release"
    if release_dir.is_dir():
        for entry in sorted(release_dir.iterdir()):
            if not entry.is_file() and not entry.is_symlink():
                continue
            is_variant_pil = entry.name.startswith("pil-") and entry.suffix in (exe_ext, "")
            is_stale_other = entry.name in (other_exe, "dine.latest.json", *other_libs)
            if is_variant_pil or is_stale_other:
                reclaimed += remove_path(
                    entry, root, dry_run=dry_run, tracked_posix=tracked_posix,
                    warnings=warnings, actions=actions, reason="stale release artifact",
                )
        if not has_build_rs:
            reclaimed += remove_path(
                release_dir / "build" / "pil", root,
                dry_run=dry_run, tracked_posix=tracked_posix,
                warnings=warnings, actions=actions, reason="obsolete build script dir",
            )
        rel_exe = release_dir / exe_name
        ref_mtime = (rel_exe.lstat().st_mtime - 2.0) if rel_exe.is_file() else cutoff
        reclaimed += prune_deps_dir(
            release_dir / "deps", root,
            exe_ext=exe_ext, other_libs=other_libs, ref_mtime=ref_mtime,
            dry_run=dry_run, tracked_posix=tracked_posix,
            warnings=warnings, actions=actions,
        )

    debug_dir = root / "target" / "debug"
    if debug_dir.is_dir():
        if not has_build_rs:
            reclaimed += remove_path(
                debug_dir / "build" / "pil", root,
                dry_run=dry_run, tracked_posix=tracked_posix,
                warnings=warnings, actions=actions, reason="obsolete build script dir",
            )
        reclaimed += prune_deps_dir(
            debug_dir / "deps", root,
            exe_ext=exe_ext, other_libs=other_libs, ref_mtime=cutoff,
            dry_run=dry_run, tracked_posix=tracked_posix,
            warnings=warnings, actions=actions,
        )
        inc_dir = debug_dir / "incremental"
        if inc_dir.is_dir():
            for entry in sorted(inc_dir.iterdir()):
                if not entry.is_dir():
                    continue
                try:
                    if entry.lstat().st_mtime < cutoff:
                        reclaimed += remove_path(
                            entry, root, dry_run=dry_run, tracked_posix=tracked_posix,
                            warnings=warnings, actions=actions, reason="stale incremental cache",
                        )
                except OSError:
                    pass
    return reclaimed


def clean_compiled_historic(
    root: Path,
    *,
    dry_run: bool,
    tracked_posix: set[str],
    warnings: list[str],
    actions: list[str],
) -> int:
    compiled_dir = root / "programs" / "compiled"
    if not compiled_dir.is_dir():
        return 0
    reclaimed = 0
    for dirpath, dirnames, _filenames in os.walk(compiled_dir, topdown=True, followlinks=False):
        keep: list[str] = []
        for dname in sorted(dirnames):
            candidate = Path(dirpath) / dname
            if dname in COMPILED_STALE_DIRS:
                reclaimed += remove_path(
                    candidate, root, dry_run=dry_run, tracked_posix=tracked_posix,
                    warnings=warnings, actions=actions, reason="historic compiled build dir",
                )
            else:
                keep.append(dname)
        dirnames[:] = keep
    return reclaimed


def sync_extra_dine_libraries(
    root: Path,
    *,
    remove_extra: bool,
    dry_run: bool,
    tracked_posix: set[str],
    warnings: list[str],
    actions: list[str],
) -> tuple[list[tuple[Path, str]], int]:
    """Find and sync (or remove) extra dine library copies across the checkout."""
    _, _, lib_name, _, other_libs = platform_names()
    canonical = root / "target" / "release" / lib_name
    canonical_hash = sha256_file(canonical) if canonical.is_file() else None
    skip_rel = {
        ".git",
        "node_modules",
        "target/release",
        "target/debug",
        "target/external-tests",
        "target/native-applications",
        "target/runtime-checks",
    }
    found: list[tuple[Path, str]] = []
    reclaimed = 0
    root_resolved = root.resolve()

    for dirpath, dirnames, filenames in os.walk(root, topdown=True, followlinks=False):
        cur = Path(dirpath)
        kept_dirs: list[str] = []
        for dname in sorted(dirnames):
            sub = cur / dname
            try:
                rel = sub.resolve().relative_to(root_resolved).as_posix()
            except ValueError:
                rel = dname
            if dname in (".git", "node_modules") or rel in skip_rel:
                continue
            kept_dirs.append(dname)
        dirnames[:] = kept_dirs

        for fname in sorted(filenames):
            fpath = cur / fname
            if fname in other_libs and cur.is_relative_to(root / "programs" / "compiled"):
                reclaimed += remove_path(
                    fpath, root, dry_run=dry_run, tracked_posix=tracked_posix,
                    warnings=warnings, actions=actions, reason="cross-OS shared library",
                )
                continue
            if fname != lib_name:
                continue
            if is_tracked_path(fpath, tracked_posix):
                found.append((fpath, "TRACKED (skipped)"))
                continue
            if canonical_hash is None:
                found.append((fpath, "NO-CANONICAL"))
                continue
            if sha256_file(fpath) == canonical_hash:
                found.append((fpath, "UP-TO-DATE"))
                continue
            rel = fpath.resolve().relative_to(root_resolved).as_posix()
            if remove_extra:
                removed = remove_path(
                    fpath, root, dry_run=dry_run, tracked_posix=tracked_posix,
                    warnings=warnings, actions=actions, reason="stale extra dine library",
                )
                reclaimed += removed
                found.append((fpath, "WOULD REMOVE" if dry_run else "REMOVED"))
            elif dry_run:
                actions.append(f"[dry-run] sync {rel} <- target/release/{lib_name}")
                found.append((fpath, "WOULD UPDATE"))
            else:
                try:
                    shutil.copy2(canonical, fpath)
                    runtime_startup.record_copy(root, canonical, fpath)
                    actions.append(f"Synced {rel} <- target/release/{lib_name}")
                    found.append((fpath, "UPDATED"))
                except OSError as error:
                    warnings.append(f"Could not sync {rel}: {error}")
                    found.append((fpath, f"ERROR ({error})"))
    return found, reclaimed


def find_remaining_pil_binaries(root: Path) -> list[Path]:
    exe_ext, exe_name, _, _, _ = platform_names()
    found: list[Path] = []
    for dirpath, dirnames, filenames in os.walk(root, topdown=True, followlinks=False):
        dirnames[:] = [
            d for d in sorted(dirnames)
            if d not in (".git", "node_modules", "external-tests", "incremental")
        ]
        for fname in sorted(filenames):
            if fname == exe_name or (
                fname.startswith("pil")
                and (fname.endswith(exe_ext) if exe_ext else "." not in fname)
            ):
                found.append(Path(dirpath) / fname)
    return found


def normalize_path_entry(entry: str, *, case_insensitive: bool = (os.name == "nt")) -> str:
    cleaned = entry.strip().strip('"').strip()
    if not cleaned:
        return ""
    cleaned = os.path.normpath(cleaned)
    if len(cleaned) > 3 and cleaned.endswith(("/", "\\")):
        cleaned = cleaned.rstrip("/\\")
    return cleaned.lower() if case_insensitive else cleaned


def update_path_entries(
    entries: list[str],
    release_dir: Path,
    debug_dir: Path,
    *,
    add: bool,
    remove: bool,
    case_insensitive: bool = (os.name == "nt"),
) -> tuple[list[str], bool]:
    """Return (updated_entries, changed) without touching OS state."""
    rel_str = os.path.normpath(str(release_dir))
    rel_norm = normalize_path_entry(rel_str, case_insensitive=case_insensitive)
    dbg_norm = normalize_path_entry(str(debug_dir), case_insensitive=case_insensitive)

    cleaned_in = [item for item in entries if item.strip()]
    seen: set[str] = set()
    filtered: list[str] = []
    for item in cleaned_in:
        norm = normalize_path_entry(item, case_insensitive=case_insensitive)
        if not norm:
            continue
        if norm == dbg_norm:
            continue
        if (add or remove) and norm == rel_norm:
            continue
        if norm in seen:
            continue
        seen.add(norm)
        filtered.append(item.strip())

    result = ([rel_str] + filtered) if add else filtered
    in_norms = [normalize_path_entry(item, case_insensitive=case_insensitive) for item in cleaned_in]
    out_norms = [normalize_path_entry(item, case_insensitive=case_insensitive) for item in result]
    return result, (in_norms != out_norms)


def read_windows_env_path(scope: str) -> tuple[list[str], int]:
    import winreg
    if scope == "user":
        hive, subkey = winreg.HKEY_CURRENT_USER, "Environment"
    else:
        hive = winreg.HKEY_LOCAL_MACHINE
        subkey = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"
    try:
        with winreg.OpenKey(hive, subkey, 0, winreg.KEY_READ) as key:
            value, reg_type = winreg.QueryValueEx(key, "Path")
            entries = [part for part in str(value).split(";") if part.strip()]
            return entries, reg_type
    except FileNotFoundError:
        return [], winreg.REG_EXPAND_SZ


def write_windows_user_path(entries: list[str], reg_type: int) -> None:
    import winreg
    joined = ";".join(entries)
    if reg_type != winreg.REG_EXPAND_SZ and "%" in joined:
        reg_type = winreg.REG_EXPAND_SZ
    with winreg.OpenKey(
        winreg.HKEY_CURRENT_USER, "Environment", 0, winreg.KEY_READ | winreg.KEY_SET_VALUE
    ) as key:
        winreg.SetValueEx(key, "Path", 0, reg_type, joined)
    result = ctypes.c_ulong()
    ctypes.windll.user32.SendMessageTimeoutW(
        0xFFFF, 0x001A, 0, "Environment", 0x0002, 5000, ctypes.byref(result)
    )


def resolve_in_path_list(filename: str, path_entries: list[str]) -> list[Path]:
    hits: list[Path] = []
    for raw in path_entries:
        expanded = os.path.expandvars(raw.strip().strip('"'))
        if not expanded:
            continue
        candidate = Path(expanded) / filename
        if candidate.is_file():
            hits.append(candidate)
    return hits


def inspect_and_update_path(
    root: Path,
    *,
    add_path: bool,
    remove_path: bool,
    dry_run: bool,
    warnings: list[str],
    actions: list[str],
) -> dict[str, object]:
    _, exe_name, lib_name, _, _ = platform_names()
    release_dir = (root / "target" / "release").resolve()
    debug_dir = (root / "target" / "debug").resolve()
    release_norm = normalize_path_entry(str(release_dir))

    info: dict[str, object] = {
        "release_dir": str(release_dir),
        "user_configured": False,
        "process_configured": False,
        "persisted_exe_hits": [],
        "persisted_lib_hits": [],
        "process_exe_hits": [],
        "process_lib_hits": [],
    }

    if os.name == "nt":
        user_entries, reg_type = read_windows_env_path("user")
        if add_path or remove_path:
            updated, changed = update_path_entries(
                user_entries, release_dir, debug_dir, add=add_path, remove=remove_path
            )
            if changed:
                verb = "Add" if add_path else "Remove"
                if dry_run:
                    actions.append(f"[dry-run] {verb} {release_dir} in Windows User PATH")
                else:
                    write_windows_user_path(updated, reg_type)
                    actions.append(f"Updated Windows User PATH ({verb.lower()}ed {release_dir})")
                    user_entries = updated
            else:
                actions.append(f"Windows User PATH already up to date ({release_dir})")
        machine_entries, _ = read_windows_env_path("machine")
        # Windows resolves Machine PATH entries before User PATH when expanding %PATH%,
        # though any pil/dine binary in User PATH works if Machine PATH has no shadowing copy.
        persisted_entries = machine_entries + user_entries
        info["user_configured"] = any(
            normalize_path_entry(e) == release_norm for e in user_entries
        )
    else:
        if add_path:
            actions.append(f'Add to your shell profile: export PATH="{release_dir}:$PATH"')
        elif remove_path:
            actions.append(f"Remove {release_dir} from your shell profile PATH")
        persisted_entries = [p for p in os.environ.get("PATH", "").split(os.pathsep) if p]
        info["user_configured"] = any(
            normalize_path_entry(e) == release_norm for e in persisted_entries
        )

    proc_entries = [p for p in os.environ.get("PATH", "").split(os.pathsep) if p]
    info["process_configured"] = any(
        normalize_path_entry(e) == release_norm for e in proc_entries
    )

    persisted_exe = resolve_in_path_list(exe_name, persisted_entries)
    persisted_lib = resolve_in_path_list(lib_name, persisted_entries)
    proc_exe = resolve_in_path_list(exe_name, proc_entries)
    proc_lib = resolve_in_path_list(lib_name, proc_entries)
    info["persisted_exe_hits"] = persisted_exe
    info["persisted_lib_hits"] = persisted_lib
    info["process_exe_hits"] = proc_exe
    info["process_lib_hits"] = proc_lib

    for label, hits in ((exe_name, persisted_exe), (lib_name, persisted_lib)):
        if hits and normalize_path_entry(str(hits[0].parent)) != release_norm:
            warnings.append(
                f"Shadowing in persisted PATH: {label} resolves to {hits[0]} before {release_dir / label}"
            )
    for label, hits in ((exe_name, proc_exe), (lib_name, proc_lib)):
        if hits and normalize_path_entry(str(hits[0].parent)) != release_norm:
            warnings.append(
                f"Shadowing in current session PATH: {label} resolves to {hits[0]}"
            )
    return info


def run_clean(args: argparse.Namespace) -> int:
    root = args.root.resolve()
    _, exe_name, lib_name, _, _ = platform_names()
    cutoff = time.time() - max(0.0, args.keep_age_hours) * 3600.0
    tracked_posix = git_tracked_posix(root)
    warnings: list[str] = []
    actions: list[str] = []
    reclaimed = 0

    reclaimed += clean_root_historic(
        root, dry_run=args.dry_run, tracked_posix=tracked_posix,
        warnings=warnings, actions=actions,
    )
    reclaimed += clean_worktrees(
        root, dry_run=args.dry_run, tracked_posix=tracked_posix,
        warnings=warnings, actions=actions,
    )
    reclaimed += clean_target_toplevel(
        root, cutoff=cutoff, dry_run=args.dry_run, tracked_posix=tracked_posix,
        warnings=warnings, actions=actions,
    )
    reclaimed += clean_release_and_debug(
        root, cutoff=cutoff, dry_run=args.dry_run, tracked_posix=tracked_posix,
        warnings=warnings, actions=actions,
    )
    reclaimed += clean_compiled_historic(
        root, dry_run=args.dry_run, tracked_posix=tracked_posix,
        warnings=warnings, actions=actions,
    )

    rel_exe = root / "target" / "release" / exe_name
    rel_lib = root / "target" / "release" / lib_name
    if not args.no_build and not args.dry_run:
        if (root / "target" / "pil-build-in-progress").exists():
            warnings.append("Shared build in progress (target/pil-build-in-progress); skipped rebuild.")
        else:
            runtime_startup.ensure(root, rel_exe, "cli", forms_model=args.forms_model)
            runtime_startup.ensure(root, rel_lib, "library", forms_model=args.forms_model)

    extra_libs, sync_reclaimed = sync_extra_dine_libraries(
        root, remove_extra=args.remove_extra_dine, dry_run=args.dry_run,
        tracked_posix=tracked_posix, warnings=warnings, actions=actions,
    )
    reclaimed += sync_reclaimed

    path_info = inspect_and_update_path(
        root, add_path=args.add_path, remove_path=args.remove_path,
        dry_run=args.dry_run, warnings=warnings, actions=actions,
    )
    remaining_exes = find_remaining_pil_binaries(root)

    print("=== PIL Runtime Clean & Sync ===")
    print(f"Root: {root}")
    for label, artifact in ((exe_name, rel_exe), (lib_name, rel_lib)):
        if artifact.is_file():
            stamp = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(artifact.stat().st_mtime))
            print(f"Canonical {label}: {artifact} (sha256:{sha256_file(artifact)[:12]} {stamp})")
        else:
            print(f"Canonical {label}: MISSING ({artifact})")

    print(f"Extra {lib_name} copies ({len(extra_libs)}):")
    for fpath, status in extra_libs:
        rel = fpath.resolve().relative_to(root).as_posix()
        print(f"  - {rel}: {status}")

    print(f"Remaining pil binaries ({len(remaining_exes)}):")
    for fpath in remaining_exes:
        rel = fpath.resolve().relative_to(root).as_posix()
        print(f"  - {rel}")

    print(
        f"PATH: target/release in user PATH={path_info['user_configured']}, "
        f"current session PATH={path_info['process_configured']}"
    )
    persisted_exe = path_info["persisted_exe_hits"]
    persisted_lib = path_info["persisted_lib_hits"]
    if persisted_exe:
        print(f"  Persisted PATH resolves {exe_name} -> {persisted_exe[0]}")
    if persisted_lib:
        print(f"  Persisted PATH resolves {lib_name} -> {persisted_lib[0]}")

    if actions:
        print(f"Actions ({len(actions)}):")
        for line in actions:
            print(f"  * {line}")
    print(f"Space reclaimed: {format_bytes(reclaimed)}")

    if warnings:
        print(f"Warnings ({len(warnings)}):", file=sys.stderr)
        for item in warnings:
            print(f"  ! {item}", file=sys.stderr)
    return 0


def self_test() -> None:
    exe_ext, exe_name, lib_name, _, other_libs = platform_names()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "Cargo.toml").write_text('[package]\nname = "pil"\n', encoding="utf-8")
        # 1. Create historic and preserved items.
        old_time = time.time() - 48 * 3600
        for rel in (
            "shadow/old",
            ".pil-patch-tmp",
            "target/old-adhoc",
            "target/host-cpu-oracle/run-old",
            "target/host-cpu-oracle/run-fresh",
            "target/external-tests/sst",
            "target/native-applications/app1",
            "target/release/build/pil",
            "target/release/deps",
            "target/debug/build/pil",
            "target/debug/deps",
            "target/debug/incremental/old-inc",
            "target/debug/incremental/fresh-inc",
            "programs/compiled/shadow",
            "programs/compiled/batch/.cargo-target",
            "programs/compiled/keep-bin",
        ):
            (root / rel).mkdir(parents=True, exist_ok=True)

        (root / "shadow" / "old" / "x.bin").write_bytes(b"old-shadow")
        (root / "target" / ".rustc_info.json").write_text("{}", encoding="utf-8")
        (root / "target" / "CACHEDIR.TAG").write_text("Signature", encoding="utf-8")
        (root / "target" / "stale.log").write_text("log", encoding="utf-8")
        (root / "target" / "host-cpu-oracle" / "run-old" / "a.txt").write_text("old", encoding="utf-8")
        (root / "target" / "host-cpu-oracle" / "run-fresh" / "b.txt").write_text("new", encoding="utf-8")
        os.utime(root / "target" / "host-cpu-oracle" / "run-old", (old_time, old_time))

        rel_exe = root / "target" / "release" / exe_name
        rel_lib = root / "target" / "release" / lib_name
        rel_exe.write_bytes(b"canonical-pil")
        rel_lib.write_bytes(b"canonical-dine-v2")

        variant_pil = root / "target" / "release" / ("pil-common" + exe_ext)
        variant_pil.write_bytes(b"variant")
        (root / "target" / "release" / "dine.latest.json").write_text("{}", encoding="utf-8")

        stale_hash_exe = root / "target" / "release" / "deps" / ("pil_cpu-0123456789abcdef" + exe_ext)
        stale_hash_pdb = root / "target" / "release" / "deps" / "pil_cpu-0123456789abcdef.pdb"
        stale_hash_exe.write_bytes(b"old-test")
        stale_hash_pdb.write_bytes(b"old-pdb")
        os.utime(stale_hash_exe, (old_time, old_time))

        other_lib = root / "target" / "release" / "deps" / other_libs[0]
        other_lib.write_bytes(b"wrong-os")

        os.utime(root / "target" / "debug" / "incremental" / "old-inc", (old_time, old_time))

        extra_lib = root / "programs" / "compiled" / lib_name
        extra_lib.write_bytes(b"stale-dine-v1")
        (root / "programs" / "compiled" / "keep-bin" / "ok.txt").write_text("keep", encoding="utf-8")

        # 2. Verify dry-run touches nothing.
        ns_dry = argparse.Namespace(
            root=root, dry_run=True, no_build=True, forms_model=None,
            keep_age_hours=12.0, remove_extra_dine=False,
            add_path=False, remove_path=False,
        )
        assert run_clean(ns_dry) == 0
        assert (root / "shadow").exists()
        assert variant_pil.exists()
        assert extra_lib.read_bytes() == b"stale-dine-v1"

        # 3. Verify real clean + sync.
        ns_run = argparse.Namespace(
            root=root, dry_run=False, no_build=True, forms_model=None,
            keep_age_hours=12.0, remove_extra_dine=False,
            add_path=False, remove_path=False,
        )
        assert run_clean(ns_run) == 0
        assert not (root / "shadow").exists()
        assert not (root / ".pil-patch-tmp").exists()
        assert not (root / "target" / "old-adhoc").exists()
        assert not (root / "target" / "stale.log").exists()
        assert not (root / "target" / "host-cpu-oracle" / "run-old").exists()
        assert (root / "target" / "host-cpu-oracle" / "run-fresh").exists()
        assert (root / "target" / "external-tests" / "sst").exists()
        assert (root / "target" / "native-applications" / "app1").exists()
        assert (root / "target" / ".rustc_info.json").exists()
        assert (root / "target" / "CACHEDIR.TAG").exists()
        assert not variant_pil.exists()
        assert not (root / "target" / "release" / "dine.latest.json").exists()
        assert not (root / "target" / "release" / "build" / "pil").exists()
        assert not stale_hash_exe.exists()
        assert not stale_hash_pdb.exists()
        assert not other_lib.exists()
        assert not (root / "target" / "debug" / "incremental" / "old-inc").exists()
        assert (root / "target" / "debug" / "incremental" / "fresh-inc").exists()
        assert not (root / "programs" / "compiled" / "shadow").exists()
        assert not (root / "programs" / "compiled" / "batch" / ".cargo-target").exists()
        assert (root / "programs" / "compiled" / "keep-bin" / "ok.txt").exists()
        assert extra_lib.read_bytes() == b"canonical-dine-v2"

        # 4. Verify --remove-extra-dine removes stale copy when canonical differs.
        extra_lib.write_bytes(b"stale-again")
        ns_rm = argparse.Namespace(
            root=root, dry_run=False, no_build=True, forms_model=None,
            keep_age_hours=12.0, remove_extra_dine=True,
            add_path=False, remove_path=False,
        )
        assert run_clean(ns_rm) == 0
        assert not extra_lib.exists()

    # 5. Verify pure PATH manipulation helper.
    rel = Path("project") / "target" / "release"
    dbg = Path("project") / "target" / "debug"
    other = str(Path("other") / "bin")
    added, changed = update_path_entries(
        [other, str(dbg), other], rel, dbg, add=True, remove=False, case_insensitive=True
    )
    assert changed and len(added) == 2
    assert normalize_path_entry(added[0], case_insensitive=True) == normalize_path_entry(str(rel), case_insensitive=True)
    _, changed_again = update_path_entries(added, rel, dbg, add=True, remove=False, case_insensitive=True)
    assert not changed_again
    removed, changed_rm = update_path_entries(added, rel, dbg, add=False, remove=True, case_insensitive=True)
    assert changed_rm and removed == [other]
    print("clean_runtime self-test passed")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT, help="repository root")
    parser.add_argument("--dry-run", action="store_true", help="preview actions without modifying files or PATH")
    parser.add_argument("--no-build", action="store_true", help="skip runtime_startup freshness build")
    parser.add_argument("--forms-model", choices=runtime_startup.FORMS_MODELS, help="override forms_model for build")
    parser.add_argument("--keep-age-hours", type=float, default=12.0,
                        help="keep test runs and debug caches newer than this many hours (default: 12)")
    parser.add_argument("--remove-extra-dine", action="store_true",
                        help="delete stale extra dine copies instead of syncing them")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--add-path", action="store_true", help="put target/release first in user PATH")
    group.add_argument("--remove-path", action="store_true", help="remove target/release from user PATH")
    parser.add_argument("--self-test", action="store_true", help="run self-tests in a temporary directory")
    args = parser.parse_args(argv)
    if args.self_test:
        self_test()
        return 0
    return run_clean(args)


if __name__ == "__main__":
    raise SystemExit(main())
