#!/usr/bin/env python3
"""Download catalogued software and optionally unpack it for PIL (Python 3.10+)."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT / "launcher") not in sys.path:
    sys.path.insert(0, str(ROOT / "launcher"))
from pil_media import resolve_disk_root

CATALOG = ROOT / "docs" / "software" / "catalog.json"
MAX_DOWNLOAD = 1024 * 1024 * 1024
MAX_UNPACKED = 2 * MAX_DOWNLOAD


def relative_name(name):
    """Reject unsafe ZIP and catalog paths on every host OS."""
    if not isinstance(name, str) or not name or "\\" in name:
        raise ValueError(f"unsafe relative path: {name!r}")
    parts = name.rstrip("/").split("/")
    reserved = {"CON", "PRN", "AUX", "NUL", "CLOCK$"}
    reserved.update(f"{prefix}{n}" for prefix in ("COM", "LPT") for n in range(1, 10))
    for part in parts:
        if (part in ("", ".", "..") or part.endswith((".", " "))
                or any(ord(c) < 32 or c in ':<>"|?*' for c in part)
                or part.split(".")[0].upper() in reserved):
            raise ValueError(f"unsafe relative path: {name!r}")
    return Path(*parts)


def secure_url(url):
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme != "https" or not parsed.hostname or parsed.username or parsed.password:
        raise ValueError(f"an HTTPS URL is required: {url}")
    return url


class HTTPSRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        secure_url(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def reject_links(path):
    for candidate in (path, *path.parents):
        if candidate.is_symlink() or (hasattr(candidate, "is_junction") and candidate.is_junction()):
            raise ValueError(f"refusing destination link: {candidate}")


def load_catalog(path=CATALOG):
    data = json.loads(path.read_text(encoding="utf-8"))
    if data.get("schema") != 1:
        raise ValueError("unsupported software catalog schema")
    ids = set()
    for item in data["packages"]:
        for key in ("id", "group"):
            if not re.fullmatch(r"[a-z][a-z0-9-]*", item[key]):
                raise ValueError(f"invalid {key}: {item[key]}")
        if item["id"] in ids:
            raise ValueError(f"duplicate package: {item['id']}")
        ids.add(item["id"])
        relative_name(item["filename"])
        if "/" in item["filename"]:
            raise ValueError("archive filenames must be basenames")
        if not re.fullmatch(r"[a-f0-9]{64}", item["sha256"]):
            raise ValueError(f"missing SHA-256: {item['id']}")
        if not item["urls"]:
            raise ValueError("at least one download URL is required")
        for url in item["urls"]:
            secure_url(url)
        if item["install"] not in ("dos", "cpm", "media"):
            raise ValueError("invalid installation kind")
        if "folder" in item:
            relative_name(item["folder"])
    return data


def transfer(url, target, timeout, transport):
    secure_url(url)
    if transport == "powershell":
        shell = shutil.which("pwsh")
        if not shell:
            raise ValueError("PowerShell 7 (pwsh) is required for this transport")
        # URL and filename are data, never interpolated into shell source.
        env = dict(os.environ, PIL_SOFTWARE_URL=url, PIL_SOFTWARE_FILE=str(target))
        script = ("$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; "
                  "Invoke-WebRequest -Uri $env:PIL_SOFTWARE_URL "
                  "-OutFile $env:PIL_SOFTWARE_FILE -MaximumRedirection 8 "
                  f"-TimeoutSec {timeout}")
        subprocess.run([shell, "-NoProfile", "-NonInteractive", "-Command", script],
                       env=env, check=True, timeout=timeout + 15,
                       creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        if target.stat().st_size > MAX_DOWNLOAD:
            raise ValueError("download exceeds size limit")
        return
    opener = urllib.request.build_opener(HTTPSRedirect())
    request = urllib.request.Request(url, headers={"User-Agent": "PIL-software-downloader/1"})
    with opener.open(request, timeout=timeout) as response, target.open("wb") as output:
        secure_url(response.geturl())
        length = response.headers.get("Content-Length")
        if length and int(length) > MAX_DOWNLOAD:
            raise ValueError("download exceeds size limit")
        total = 0
        while chunk := response.read(1024 * 1024):
            total += len(chunk)
            if total > MAX_DOWNLOAD:
                raise ValueError("download exceeds size limit")
            output.write(chunk)


def fetch(item, folder, timeout=120, transport="urllib"):
    reject_links(folder)
    folder.mkdir(parents=True, exist_ok=True)
    target = folder / item["filename"]
    if target.exists() or target.is_symlink():
        if target.is_file() and not target.is_symlink() and digest(target) == item["sha256"]:
            print(f"  cached and verified: {target}")
            return target
        raise ValueError(f"existing download differs; move it aside before retrying: {target}")
    errors = []
    for url in item["urls"]:
        fd, raw = tempfile.mkstemp(prefix=".download-", dir=folder)
        os.close(fd)
        partial = Path(raw)
        try:
            print(f"  downloading {url}", flush=True)
            transfer(url, partial, timeout, transport)
            if digest(partial) != item["sha256"]:
                raise ValueError("SHA-256 mismatch (upstream may have changed; nothing installed)")
            # Exclusive creation also protects against another downloader finishing first.
            try:
                if os.name == "nt":
                    # Windows rename is exclusive and atomic; it also works on
                    # filesystems and sandboxes that do not permit hard links.
                    os.rename(partial, target)
                else:
                    os.link(partial, target)
            except FileExistsError:
                if target.is_symlink() or digest(target) != item["sha256"]:
                    raise ValueError(f"concurrent conflicting download: {target}")
            print(f"  verified: {target}")
            return target
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            errors.append(f"{url}: {error}")
        finally:
            partial.unlink(missing_ok=True)
    raise ValueError("download failed:\n  " + "\n  ".join(errors))


def matching_files(root, wanted):
    """Index only relevant names in an existing CP/M disk tree; follow no links."""
    result = {}
    if not root.is_dir():
        return result
    for parent, directories, files in os.walk(root, followlinks=False):
        directories[:] = [d for d in directories if not (Path(parent) / d).is_symlink()]
        for name in files:
            if name.casefold() in wanted:
                path = Path(parent) / name
                if not path.is_symlink():
                    result.setdefault(name.casefold(), []).append(path)
    return result


def installed_cpm(item, disk):
    expected = item.get("reuse_files", {})
    index = matching_files(disk, {name.casefold() for name in expected})
    return bool(expected) and all(
        any(digest(path) == sha for path in index.get(name.casefold(), []))
        for name, sha in expected.items())


def checked_members(archive):
    infos = archive.infolist()
    if len(infos) > 20000 or sum(i.file_size for i in infos) > MAX_UNPACKED:
        raise ValueError("archive exceeds extraction limits")
    seen = {}
    for info in infos:
        # ZipInfo normalizes backslashes on Windows and truncates NUL names.
        # Validate the original name before either transformation can hide it.
        path = relative_name(info.orig_filename)
        mode = info.external_attr >> 16
        if stat.S_IFMT(mode) not in (0, stat.S_IFREG, stat.S_IFDIR):
            raise ValueError(f"archive contains a special file: {info.filename}")
        if info.flag_bits & 1:
            raise ValueError("encrypted ZIP entries are unsupported")
        key = path.as_posix().casefold()
        if key in seen:
            raise ValueError(f"duplicate archive path: {info.filename}")
        seen[key] = info.is_dir()
    for key in seen:
        for parent in PurePosixPath(key).parents:
            if str(parent) in seen and not seen[str(parent)]:
                raise ValueError(f"file/directory archive collision: {key}")
    return infos


def case_path(root, relative):
    """DOS/CP/M names are insensitive to case, even on a Linux host."""
    path = root
    for part in relative.parts:
        if path.is_symlink():
            raise ValueError(f"refusing destination symlink: {path}")
        if path.exists() and not path.is_dir():
            raise ValueError(f"destination parent is a file: {path}")
        candidates = [p for p in path.iterdir() if p.name.casefold() == part.casefold()] if path.is_dir() else []
        if len(candidates) > 1:
            raise ValueError(f"ambiguous destination name: {path / part}")
        path = candidates[0] if candidates else path / part
    if path.is_symlink():
        raise ValueError(f"refusing destination symlink: {path}")
    return path


def unpack(archive_path, destination, disk=None):
    """Validate and stage everything before adding files; never replace user files."""
    reject_links(destination)
    with zipfile.ZipFile(archive_path) as archive, tempfile.TemporaryDirectory() as raw:
        infos = checked_members(archive)
        stage = Path(raw)
        for info in infos:
            if not info.is_dir():
                target = stage / relative_name(info.filename)
                target.parent.mkdir(parents=True, exist_ok=True)
                with archive.open(info) as source, target.open("xb") as output:
                    shutil.copyfileobj(source, output)
        existing = matching_files(disk, {p.name.casefold() for p in stage.rglob("*") if p.is_file()}) if disk else {}
        planned = []
        reused = 0
        for source in sorted(stage.rglob("*")):
            if not source.is_file():
                continue
            sha = digest(source)
            if any(digest(p) == sha for p in existing.get(source.name.casefold(), [])):
                reused += 1
                continue
            target = case_path(destination, source.relative_to(stage))
            if not target.resolve().is_relative_to(destination.resolve()):
                raise ValueError(f"destination escapes its root: {target}")
            if target.exists():
                if target.is_file() and digest(target) == sha:
                    reused += 1
                    continue
                raise ValueError(f"keeping existing file; unpack refused: {target}")
            planned.append((source, target))
        for source, target in planned:
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as output, source.open("rb") as input_file:
                shutil.copyfileobj(input_file, output)
        print(f"  unpacked {len(planned)} files, reused {reused}: {destination}")


def install_destination(item, downloads, drive, disk, cpm_drive):
    if item["install"] == "dos":
        return drive / "APPS" / item["folder"]
    if item["install"] == "cpm":
        letter = case_path(disk, Path(cpm_drive))
        user = case_path(letter, Path("0"))
        return user if user.is_dir() or not letter.exists() else letter
    return downloads / item["group"] / item["id"] / "files"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("packages", nargs="*", help="package IDs shown by --list")
    parser.add_argument("--list", action="store_true", help="list packages without network access")
    parser.add_argument("--sources", action="store_true", help="show curated archive and publisher links")
    parser.add_argument("--group", action="append", default=[], help="select a group; repeat or use all")
    parser.add_argument("--dry-run", action="store_true", help="show sources and paths without writing")
    parser.add_argument("--unpack", action="store_true", help="also unpack ZIPs; keep archives and existing files")
    parser.add_argument("--destination", type=Path, default=ROOT / "images" / "software")
    parser.add_argument("--dos-drive", "--hd-folder", dest="dos_drive", type=Path,
                        default=Path(os.environ.get("PILDRIVE", ROOT / "driveD")),
                        help="software folder: mount as DOS D: or pass to PIL --hd-folder when booting")
    parser.add_argument("--cpm-disk", help="existing disks tree (also PIL_CPM_DISK; relative to PIL root)")
    parser.add_argument("--cpm-drive", default="A", choices=list("ABCDEFGHIJKLMNOP"))
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--transport", choices=("urllib", "powershell"), default="urllib",
                        help="powershell uses PowerShell 7's trusted HTTPS client")
    args = parser.parse_args(argv)
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    data = load_catalog()
    by_id = {p["id"]: p for p in data["packages"]}
    groups = {p["group"] for p in data["packages"]}
    unknown = set(args.packages) - by_id.keys() | (set(args.group) - groups - {"all"})
    if unknown:
        parser.error("unknown package or group: " + ", ".join(sorted(unknown)))
    if args.sources:
        for source in data["sources"]:
            print(f"{source['title']}\n  {source['url']}\n  {source['note']}")
    if args.list or not (args.packages or args.group or args.sources):
        for item in data["packages"]:
            print(f"{item['id']:16} {item['group']:8} {item['title']} ({item['version']})")
            print(f"  {item['description']}\n  PIL: {item['compatibility']}")
        print("\nPreview: python tools/download_software.py --group dos --dry-run")
        return 0
    selected = [p for p in data["packages"] if p["id"] in args.packages
                or p["group"] in args.group or "all" in args.group]
    disk = resolve_disk_root(args.cpm_disk).resolve()
    downloads, drive = args.destination.resolve(), args.dos_drive.resolve()
    if any(p["install"] == "cpm" for p in selected):
        print(f"CP/M disks: {disk}\n  Set PIL_CPM_DISK to share this tree with the CP/M shortcut.")
    failed = 0
    for item in selected:
        print(f"\n{item['title']} ({item['version']})\n  PIL: {item['compatibility']}")
        try:
            if item["install"] == "cpm" and installed_cpm(item, disk):
                print(f"  reused installed utilities in {disk}; no download or second disk tree")
                continue
            folder = downloads / item["group"] / item["id"]
            destination = install_destination(item, downloads, drive, disk, args.cpm_drive)
            if args.dry_run:
                print(f"  source: {item['urls'][0]}\n  download: {folder / item['filename']}")
                if args.unpack and item["filename"].lower().endswith(".zip"):
                    print(f"  unpack to: {destination}")
                continue
            archive = fetch(item, folder, args.timeout, args.transport)
            if args.unpack and archive.suffix.lower() == ".zip":
                unpack(archive, destination, disk if item["install"] == "cpm" else None)
            print(f"  next: {item['usage']}")
        except (OSError, ValueError, zipfile.BadZipFile, RuntimeError) as error:
            failed += 1
            print(f"  ERROR: {error}", file=sys.stderr)
    return 1 if failed else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError) as error:
        sys.exit(f"ERROR: {error}")
