#!/usr/bin/env python3
"""Cross-platform installer, updater, and prerequisite checker for PIL (Python 3.10+).

Works both as a headless CLI and as the backend for the Setup / Install dialog
in `launcher/pil_launcher.py`. Never runs privileged or package-manager installs
without explicit confirmation (`--yes` on CLI, confirmation dialog in GUI).
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import sys
import tempfile
from typing import Callable
import urllib.parse
import urllib.request
import zipfile

if str(Path(__file__).resolve().parent) not in sys.path:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
import pil_media as media

ROOT = Path(__file__).resolve().parents[1]
REPO_GIT_URL = "https://github.com/pyTony/PIL-Processor-Instruction-Language.git"
REPO_ZIP_URL = "https://codeload.github.com/pyTony/PIL-Processor-Instruction-Language/zip/refs/heads/{branch}"
MAX_REPO_ZIP = 256 * 1024 * 1024
MAX_REPO_UNPACKED = 512 * 1024 * 1024


@dataclass(frozen=True)
class ToolStatus:
    name: str
    available: bool
    detail: str = ""
    path: str = ""


@dataclass(frozen=True)
class InstallStep:
    name: str
    description: str
    command: tuple[str, ...]
    optional: bool = False


def _probe_version(cmd: list[str], timeout: int = 8) -> str:
    try:
        out = subprocess.run(
            cmd, capture_output=True, text=True, timeout=timeout, check=False,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        text = (out.stdout or out.stderr or "").strip()
        return text.splitlines()[0] if text else ""
    except (OSError, subprocess.SubprocessError):
        return ""


def _check_cmd(label: str, exe: str, version_arg: str = "--version") -> ToolStatus:
    found = shutil.which(exe)
    if not found:
        return ToolStatus(label, False, "not found")
    return ToolStatus(label, True, _probe_version([found, version_arg]) or found, found)


def _check_c_toolchain() -> ToolStatus:
    if sys.platform == "win32":
        cl = shutil.which("cl.exe")
        if cl:
            return ToolStatus("C Build Tools", True, "cl.exe found", cl)
        vswhere = Path(os.environ.get("ProgramFiles(x86)", "C:/Program Files (x86)")) / (
            "Microsoft Visual Studio/Installer/vswhere.exe"
        )
        if vswhere.is_file():
            out = _probe_version([
                str(vswhere), "-latest", "-products", "*",
                "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                "-property", "installationPath",
            ])
            if out:
                return ToolStatus("C Build Tools", True, "MSVC Build Tools installed", out)
        return ToolStatus("C Build Tools", False, "MSVC Build Tools not found")
    for candidate in ("cc", "gcc", "clang"):
        found = shutil.which(candidate)
        if found:
            return ToolStatus("C Build Tools", True, _probe_version([found, "--version"]) or candidate, found)
    return ToolStatus("C Build Tools", False, "no C compiler (cc/gcc/clang) found")


def _check_tkinter() -> ToolStatus:
    try:
        import tkinter  # noqa: F401
        return ToolStatus("Tkinter (GUI)", True, "available", sys.executable)
    except ImportError:
        return ToolStatus("Tkinter (GUI)", False, "not installed")


def _check_x11_dev() -> ToolStatus:
    if sys.platform == "win32":
        return ToolStatus("X11 headers", True, "not needed on Windows")
    if Path("/usr/include/X11/Xlib.h").is_file():
        return ToolStatus("X11 headers", True, "Xlib.h present", "/usr/include/X11/Xlib.h")
    pkg = shutil.which("pkg-config")
    if pkg:
        rc = subprocess.run([pkg, "--exists", "x11"], capture_output=True, check=False).returncode
        if rc == 0:
            return ToolStatus("X11 headers", True, "pkg-config x11 ok", pkg)
    return ToolStatus("X11 headers", False, "libx11-dev not found (optional, for --features x11)")


def detect_linux_pkg_manager() -> str | None:
    """Return the first detected Linux package manager, or None."""
    for pm in ("apt-get", "dnf", "pacman", "zypper"):
        if shutil.which(pm):
            return pm
    return None


def detect_environment(root: Path = ROOT) -> dict[str, ToolStatus]:
    """Inspect build tools, optional GUI dependencies, and built PIL binaries."""
    root = Path(root)
    try:
        eng = media.find_engine(root)
        engine_status = ToolStatus("PIL engine", True, str(eng.name), str(eng))
    except SystemExit:
        engine_status = ToolStatus("PIL engine", False, "not built yet")

    cpm = next((p for p in media.cpm_executable_candidates(root) if p.is_file()), None)
    cpm_status = (
        ToolStatus("CP/M shell", True, str(cpm.name), str(cpm))
        if cpm else ToolStatus("CP/M shell", False, "not built yet (optional)")
    )

    py_ver = sys.version.split()[0]
    info = {
        "git": _check_cmd("Git", "git"),
        "rustc": _check_cmd("Rust (rustc)", "rustc"),
        "cargo": _check_cmd("Cargo", "cargo"),
        "c_toolchain": _check_c_toolchain(),
        "python": ToolStatus("Python", True, f"Python {py_ver}", sys.executable),
        "tkinter": _check_tkinter(),
        "x11_dev": _check_x11_dev(),
        "pil_engine": engine_status,
        "pil_cpm": cpm_status,
    }
    return info


def prerequisite_install_plan(
    env_info: dict[str, ToolStatus],
    *,
    include_rust: bool = True,
    include_python: bool = False,
    include_build_tools: bool = True,
    platform_name: str | None = None,
    pkg_manager: str | None = None,
) -> list[InstallStep]:
    """Build an ordered list of explicit commands to install missing prerequisites."""
    plat = platform_name or sys.platform
    steps: list[InstallStep] = []
    need_rust = include_rust and (
        not env_info.get("rustc", ToolStatus("", False)).available
        or not env_info.get("cargo", ToolStatus("", False)).available
    )
    need_cc = include_build_tools and not env_info.get("c_toolchain", ToolStatus("", False)).available
    need_py = include_python and (
        not env_info.get("python", ToolStatus("", False)).available
        or not env_info.get("tkinter", ToolStatus("", False)).available
    )

    if plat == "win32":
        if need_rust:
            steps.append(InstallStep(
                "Rust & Cargo",
                "Install Rust toolchain via winget (official fallback: https://win.rustup.rs/x86_64).",
                ("winget", "install", "--id", "Rustlang.Rustup", "-e"),
            ))
        if need_cc:
            steps.append(InstallStep(
                "Visual Studio 2022 Build Tools (C Linker)",
                "Install MSVC C++ build tools required by rustc on Windows.",
                (
                    "winget", "install", "--id", "Microsoft.VisualStudio.2022.BuildTools", "-e",
                    "--override",
                    "--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended",
                ),
            ))
        if need_py:
            steps.append(InstallStep(
                "Python 3.12 (with Tk)",
                "Optional: install Python 3.12 with Tkinter for the graphical launcher and helpers.",
                ("winget", "install", "--id", "Python.Python.3.12", "-e"),
                optional=True,
            ))
        return steps

    # Linux / Unix
    pm = pkg_manager if pkg_manager is not None else detect_linux_pkg_manager()
    packages: list[str] = []
    if need_cc:
        packages.extend({
            "apt-get": ["build-essential", "curl", "pkg-config"],
            "dnf": ["gcc", "make", "curl", "pkgconf-pkg-config"],
            "pacman": ["base-devel", "curl", "pkgconf"],
            "zypper": ["gcc", "make", "curl", "pkg-config"],
        }.get(pm or "", []))
    if need_py:
        packages.extend({
            "apt-get": ["python3", "python3-tk"],
            "dnf": ["python3", "python3-tkinter"],
            "pacman": ["python", "tk"],
            "zypper": ["python3", "python3-tk"],
        }.get(pm or "", []))
    if include_build_tools and not env_info.get("x11_dev", ToolStatus("", True)).available:
        packages.extend({
            "apt-get": ["libx11-dev", "libxcursor-dev", "libxrandr-dev", "libxi-dev"],
            "dnf": ["libX11-devel", "libXcursor-devel", "libXrandr-devel", "libXi-devel"],
            "pacman": ["libx11", "libxcursor", "libxrandr", "libxi"],
            "zypper": ["libX11-devel", "libXcursor-devel", "libXrandr-devel", "libXi-devel"],
        }.get(pm or "", []))

    if packages and pm:
        deduped = list(dict.fromkeys(packages))
        if pm == "apt-get":
            cmd = ("sudo", "apt-get", "install", "-y", *deduped)
        elif pm == "dnf":
            cmd = ("sudo", "dnf", "install", "-y", *deduped)
        elif pm == "pacman":
            cmd = ("sudo", "pacman", "-S", "--needed", "--noconfirm", *deduped)
        else:
            cmd = ("sudo", "zypper", "install", "-y", *deduped)
        steps.append(InstallStep(
            f"System packages ({pm})",
            f"Install build tools and optional libraries using {pm}.",
            cmd,
            optional=not need_cc,
        ))
    if need_rust:
        steps.append(InstallStep(
            "Rust & Cargo",
            "Install Rust toolchain via official rustup script.",
            ("sh", "-c", "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y"),
        ))
    return steps


def _secure_url(url: str) -> str:
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme != "https" or not parsed.hostname or parsed.username or parsed.password:
        raise ValueError(f"HTTPS URL required: {url}")
    return url


class _HTTPSRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        _secure_url(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def _validate_branch(branch: str) -> str:
    if not re.fullmatch(r"[A-Za-z0-9._/-]+", branch) or ".." in branch or branch.startswith(("/", "-")):
        raise ValueError(f"invalid branch name: {branch!r}")
    return branch


def _safe_extract_zipball(archive_path: Path, dest: Path) -> int:
    """Safely extract a GitHub zipball into `dest`, stripping its single top-level directory."""
    dest = Path(dest)
    dest.mkdir(parents=True, exist_ok=True)
    extracted = 0
    with zipfile.ZipFile(archive_path) as zf:
        infos = zf.infolist()
        if len(infos) > 50000 or sum(i.file_size for i in infos) > MAX_REPO_UNPACKED:
            raise ValueError("archive exceeds extraction limits")
        total = 0
        for info in infos:
            raw = info.orig_filename
            if "\\" in raw or raw.startswith("/"):
                raise ValueError(f"unsafe archive path: {raw!r}")
            parts = PurePosixPath(raw).parts
            if not parts or any(p in ("..", "", ".") for p in parts):
                raise ValueError(f"unsafe archive path: {raw!r}")
            mode = info.external_attr >> 16
            if stat.S_IFMT(mode) not in (0, stat.S_IFREG, stat.S_IFDIR):
                raise ValueError(f"unsupported special file in archive: {raw!r}")
            if info.flag_bits & 1:
                raise ValueError("encrypted ZIP entries are unsupported")
            if len(parts) < 2:
                continue  # top-level archive folder
            rel = Path(*parts[1:])
            target = (dest / rel).resolve()
            if not target.is_relative_to(dest.resolve()):
                raise ValueError(f"archive entry escapes destination: {raw!r}")
            if info.is_dir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            total += info.file_size
            if total > MAX_REPO_UNPACKED:
                raise ValueError("archive exceeds extraction size limit")
            target.parent.mkdir(parents=True, exist_ok=True)
            with zf.open(info) as src, target.open("wb") as out:
                shutil.copyfileobj(src, out)
            extracted += 1
    return extracted


def _run_stream(cmd: list[str], cwd: Path | None, log: Callable[[str], None] | None) -> int:
    emit = log or print
    emit(f"$ {' '.join(cmd)}")
    proc = subprocess.Popen(
        cmd, cwd=str(cwd) if cwd else None, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        text=True, encoding="utf-8", errors="replace",
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    )
    assert proc.stdout is not None
    for line in proc.stdout:
        emit(line.rstrip())
    return proc.wait()


def update_pil_main(
    dest: Path,
    *,
    branch: str = "main",
    log: Callable[[str], None] | None = None,
) -> str:
    """Clone or fast-forward update PIL `branch` using git when available, else HTTPS zipball."""
    emit = log or print
    branch = _validate_branch(branch)
    dest = Path(dest).resolve()
    git = shutil.which("git")

    if (dest / ".git").exists() and git:
        status = subprocess.run(
            [git, "-C", str(dest), "status", "--porcelain"],
            capture_output=True, text=True, check=False,
        )
        if status.returncode != 0:
            raise ValueError(f"git status failed in {dest}: {status.stderr.strip()}")
        if status.stdout.strip():
            raise ValueError(
                f"Working tree at {dest} has uncommitted changes. Commit or stash them before updating."
            )
        cur = subprocess.run(
            [git, "-C", str(dest), "branch", "--show-current"],
            capture_output=True, text=True, check=True,
        ).stdout.strip()
        rc = _run_stream([git, "-C", str(dest), "fetch", "origin", branch], None, emit)
        if rc != 0:
            raise RuntimeError(f"git fetch origin {branch} failed (exit {rc})")
        if cur == branch:
            rc = _run_stream([git, "-C", str(dest), "pull", "--ff-only", "origin", branch], None, emit)
            if rc != 0:
                raise RuntimeError(f"git pull --ff-only origin {branch} failed (exit {rc})")
            return f"Updated {dest} on branch '{branch}'."
        return f"Fetched origin/{branch} into {dest} (currently on branch '{cur}'; switch manually to update)."

    if git and (not dest.exists() or not any(dest.iterdir())):
        dest.parent.mkdir(parents=True, exist_ok=True)
        rc = _run_stream([git, "clone", "--branch", branch, "--single-branch", REPO_GIT_URL, str(dest)], None, emit)
        if rc != 0:
            raise RuntimeError(f"git clone failed (exit {rc})")
        return f"Cloned PIL '{branch}' to {dest}."

    url = _secure_url(REPO_ZIP_URL.format(branch=branch))
    emit(f"Downloading {url} ...")
    dest.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix="pil-update-", suffix=".zip")
    os.close(fd)
    archive = Path(tmp_name)
    try:
        opener = urllib.request.build_opener(_HTTPSRedirect())
        req = urllib.request.Request(url, headers={"User-Agent": "PIL-installer/1"})
        with opener.open(req, timeout=180) as resp, archive.open("wb") as out:
            _secure_url(resp.geturl())
            total = 0
            while chunk := resp.read(1024 * 1024):
                total += len(chunk)
                if total > MAX_REPO_ZIP:
                    raise ValueError("download exceeds size limit")
                out.write(chunk)
        count = _safe_extract_zipball(archive, dest)
        emit(f"Extracted {count} files to {dest}")
        return f"Updated {dest} from {branch} archive ({count} files)."
    finally:
        archive.unlink(missing_ok=True)


def build_pil(
    dest: Path,
    *,
    release: bool = True,
    build_cpm: bool = False,
    log: Callable[[str], None] | None = None,
) -> None:
    """Build `pil` (and optionally `pil_cpm`) using cargo."""
    emit = log or print
    cargo = shutil.which("cargo")
    if not cargo:
        raise RuntimeError("cargo not found. Install Rust first via Setup / Install.")
    dest = Path(dest).resolve()
    cmd = [cargo, "build", "--locked"]
    if release:
        cmd.append("--release")
    rc = _run_stream(cmd, dest, emit)
    if rc != 0:
        raise RuntimeError(f"PIL build failed (exit {rc})")
    if build_cpm:
        cpm_cmd = [cargo, "build", "--locked", "-p", "pil-z80", "--example", "pil_cpm"]
        if release:
            cpm_cmd.append("--release")
        rc = _run_stream(cpm_cmd, dest, emit)
        if rc != 0:
            raise RuntimeError(f"CP/M shell build failed (exit {rc})")
    emit("Build complete.")


def format_status_report(env_info: dict[str, ToolStatus]) -> str:
    lines = []
    for item in env_info.values():
        mark = "[OK]" if item.available else "[MISSING]"
        lines.append(f"{mark:9s} {item.name}: {item.detail}")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd")
    sub.add_parser("check", help="Check installed build tools and PIL binaries")

    p_upd = sub.add_parser("update", help="Download or fast-forward update PIL branch")
    p_upd.add_argument("--dest", type=Path, default=ROOT)
    p_upd.add_argument("--branch", default="main")

    p_bld = sub.add_parser("build", help="Build PIL (and optionally pil_cpm)")
    p_bld.add_argument("--dest", type=Path, default=ROOT)
    p_bld.add_argument("--debug", action="store_true")
    p_bld.add_argument("--cpm", action="store_true")

    p_dep = sub.add_parser("install-deps", help="Show or run prerequisite install commands")
    p_dep.add_argument("--rust", action="store_true", default=True)
    p_dep.add_argument("--no-rust", dest="rust", action="store_false")
    p_dep.add_argument("--build-tools", action="store_true", default=True)
    p_dep.add_argument("--no-build-tools", dest="build_tools", action="store_false")
    p_dep.add_argument("--python", action="store_true", default=False)
    p_dep.add_argument("--yes", action="store_true", help="Actually execute commands (otherwise dry-run)")

    args = parser.parse_args(argv)
    if args.cmd in (None, "check"):
        info = detect_environment(ROOT)
        print(format_status_report(info))
        return 0
    if args.cmd == "update":
        print(update_pil_main(args.dest, branch=args.branch))
        return 0
    if args.cmd == "build":
        build_pil(args.dest, release=not args.debug, build_cpm=args.cpm)
        return 0
    if args.cmd == "install-deps":
        info = detect_environment(ROOT)
        steps = prerequisite_install_plan(
            info, include_rust=args.rust, include_python=args.python, include_build_tools=args.build_tools
        )
        if not steps:
            print("All requested prerequisites are already installed.")
            return 0
        for step in steps:
            print(f"- {step.name}: {step.description}")
            print(f"  {' '.join(step.command)}")
        if not args.yes:
            print("\nDry run only. Re-run with --yes to execute these commands.")
            return 0
        for step in steps:
            rc = _run_stream(list(step.command), None, print)
            if rc != 0:
                print(f"Step failed with exit code {rc}: {step.name}", file=sys.stderr)
                return rc
        return 0
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
