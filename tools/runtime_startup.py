"""Shared make-style startup checks for PIL's CLI and Dine library."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys


def git_status(root: Path, *, gui: bool = False) -> str:
    if not (root / ".git").exists():
        return ""
    try:
        result = subprocess.run(["git", "status", "--porcelain=v2", "--branch"],
                                cwd=root, capture_output=True, text=True)
    except OSError:
        print("Warning: Git is unavailable; repository status could not be checked.", file=sys.stderr)
        return ""
    if result.returncode:
        print("Warning: could not read Git status.", file=sys.stderr)
        return ""
    lines = result.stdout.splitlines()
    branch = next((s[len("# branch.head "):] for s in lines if s.startswith("# branch.head ")), "unknown")
    ahead = next((s[len("# branch.ab "):] for s in lines if s.startswith("# branch.ab ")), "")
    tracked = sum(s.startswith(("1 ", "2 ", "u ")) for s in lines)
    untracked = sum(s.startswith("? ") for s in lines)
    text = f"Git: {branch}; {tracked} changed, {untracked} untracked"
    if ahead:
        text += f"; ahead/behind {ahead} (known upstream state)"
    print(text, file=sys.stderr)
    if branch not in ("dev", "main"):
        warning = f"Warning: branch is {branch}, not dev/main."
        print(warning, file=sys.stderr)
        if gui and os.name == "nt":
            import ctypes
            ctypes.windll.user32.MessageBoxW(None, text + "\n\n" + warning, "PIL startup", 0x30)
    return text


def fingerprint(root: Path) -> str:
    inputs = [root / name for name in ("Cargo.toml", "Cargo.lock", "build.rs",
                                      ".cargo/config", ".cargo/config.toml")]
    inputs += [p for folder in ("src", "crates", "isa") for p in (root / folder).rglob("*") if p.is_file()]
    digest = hashlib.sha256()
    for path in sorted(set(inputs)):
        if path.is_file():
            digest.update(path.relative_to(root).as_posix().encode() + b"\0")
            digest.update(path.read_bytes())
            digest.update(b"\0")
    for key, value in sorted(os.environ.items()):
        if key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTC", "RUSTC_WRAPPER", "RUSTUP_TOOLCHAIN") or key.startswith("CARGO_PROFILE_"):
            digest.update((key + "=" + value).encode() + b"\0")
    return digest.hexdigest()


FORMS_MODELS = ("full", "compact", "none")


def selected_config(root: Path, explicit: Path | None = None) -> Path | None:
    if explicit is not None:
        return explicit
    env_config = os.environ.get("PILDOS_CONFIG", "").strip()
    if env_config:
        return Path(env_config)
    default = root / "pildos.conf"
    return default if default.is_file() else None


def read_forms_model(root: Path, config: Path | None = None) -> str:
    path = selected_config(root, config)
    if path is None or not path.is_file():
        return "full"
    found: str | None = None
    for index, raw in enumerate(path.read_text(encoding="utf-8-sig").splitlines(), start=1):
        line = raw.strip()
        if line.startswith("#@"):
            line = line[2:].strip()
        elif not line or line.startswith(("#", ";")):
            continue
        if "=" not in line:
            continue
        key, value = line.split("=", 1)
        if key.strip().lower().replace("-", "_") == "forms_model":
            if found is not None:
                raise ValueError(f"duplicate forms_model on config line {index}")
            model = value.strip().lower()
            if model not in FORMS_MODELS:
                raise ValueError(f"forms_model must be full, compact or none on config line {index}")
            found = model
    return found or "full"


def cargo_features(kind: str, forms_model: str) -> list[str]:
    if forms_model not in FORMS_MODELS:
        raise ValueError(f"forms_model must be full, compact or none, got {forms_model!r}")
    features = ["dine-library"] if kind == "library" else []
    if forms_model == "compact":
        features.append("common-forms")
    elif forms_model == "none":
        features.append("compact-interpreter")
    return ["--features", ",".join(features)] if features else []


def stamp_path(root: Path, output: Path) -> Path:
    identity = hashlib.sha256(str(output.resolve()).encode()).hexdigest()[:16]
    return root / "target" / "runtime-checks" / (identity + ".json")


def current(
    root: Path,
    output: Path,
    kind: str,
    *,
    forms_model: str | None = None,
    config: Path | None = None,
) -> bool:
    if (root / "target" / "pil-build-in-progress").exists() or not output.is_file():
        return False
    model = forms_model if forms_model is not None else read_forms_model(root, config)
    try:
        stamp = json.loads(stamp_path(root, output).read_text(encoding="utf-8"))
        return (isinstance(stamp, dict) and stamp.get("kind") == kind
                and stamp.get("forms_model", "full") == model
                and stamp.get("inputs") == fingerprint(root)
                and stamp.get("output") == hashlib.sha256(output.read_bytes()).hexdigest())
    except (OSError, ValueError):
        # Adopt a pre-existing CLI build using the Retro launcher's original
        # timestamp check. A library or non-default forms model needs one Cargo check.
        if kind == "cli" and model == "full":
            inputs = [root / n for n in ("Cargo.toml", "Cargo.lock", "build.rs")]
            inputs += [p for folder in ("src", "crates", "isa", ".cargo") for p in (root / folder).rglob("*") if p.is_file()]
            return not any(p.is_file() and p.stat().st_mtime_ns > output.stat().st_mtime_ns for p in inputs)
        return False


def record_copy(root: Path, source: Path, output: Path) -> None:
    """Keep a deployed shared library tied to its verified common build."""
    if not current(root, source, "library"):
        return
    data = stamp_path(root, source).read_text(encoding="utf-8")
    record = json.loads(data)
    if record["output"] == hashlib.sha256(output.read_bytes()).hexdigest():
        destination = stamp_path(root, output)
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_text(data, encoding="utf-8")


def show_build_progress() -> None:
    """Make an otherwise hidden shortcut build visible until this process exits."""
    if os.name != "nt":
        return
    import ctypes
    kernel = ctypes.windll.kernel32
    kernel.GetConsoleWindow.restype = ctypes.c_void_p
    window = kernel.GetConsoleWindow()
    if not window:
        if not kernel.AllocConsole():
            return
        window = kernel.GetConsoleWindow()
        sys.stdout = open("CONOUT$", "w", encoding="utf-8", buffering=1)
        sys.stderr = open("CONOUT$", "w", encoding="utf-8", buffering=1)
    user = ctypes.windll.user32
    user.ShowWindow.argtypes = (ctypes.c_void_p, ctypes.c_int)
    user.IsWindowVisible.argtypes = (ctypes.c_void_p,)
    user.ShowWindow(window, 1)
    # WshShell.Run style 0 can override the process's first ShowWindow call.
    if not user.IsWindowVisible(window):
        user.ShowWindow(window, 1)
    kernel.SetConsoleTitleW("Updating PIL DOS")
    print("Updating PIL DOS. It will open when this finishes; please keep this window open.",
          file=sys.stderr, flush=True)


def ensure(
    root: Path,
    output: Path,
    kind: str,
    *,
    check_only: bool = False,
    gui: bool = False,
    forms_model: str | None = None,
    config: Path | None = None,
) -> Path:
    root, output = root.resolve(), output.resolve()
    if not output.is_relative_to(root) and output.is_file():
        print(f"Using explicitly selected external runtime: {output}", file=sys.stderr)
        return output
    model = forms_model if forms_model is not None else read_forms_model(root, config)
    if current(root, output, kind, forms_model=model, config=config):
        stamp = stamp_path(root, output)
        if kind == "cli" and not stamp.exists() and not check_only and (root / "Cargo.toml").is_file():
            stamp.parent.mkdir(parents=True, exist_ok=True)
            stamp.write_text(json.dumps({"kind": kind, "forms_model": model, "inputs": fingerprint(root),
                                        "output": hashlib.sha256(output.read_bytes()).hexdigest()}) + "\n", encoding="utf-8")
        print(f"Runtime up to date: {output}", file=sys.stderr)
        return output
    marker = root / "target" / "pil-build-in-progress"
    if marker.exists():
        raise ValueError("A shared runtime build is in progress; wait for it to finish.")
    if check_only:
        raise ValueError(f"Runtime needs a freshness/build check: {output}")
    if not (root / "Cargo.toml").is_file() and output.is_file():
        return output  # Installed binary without a source checkout.
    if shutil.which("cargo") is None:
        raise ValueError("Runtime is missing or stale; install Cargo to build it.")
    inputs = fingerprint(root)
    output.parent.mkdir(parents=True, exist_ok=True)
    marker.parent.mkdir(parents=True, exist_ok=True)
    marker.mkdir()
    profile = "debug" if output.parent.name == "debug" else "release"
    command = ["cargo", "build", "--locked"]
    if profile == "release":
        command.append("--release")
    if kind == "library":
        command.append("--lib")
    command += cargo_features(kind, model)
    env = os.environ.copy()
    env.pop("CARGO_BUILD_TARGET", None)
    env.pop("CARGO_TARGET_DIR", None)
    try:
        if gui:
            show_build_progress()
        print(f"Checking/building shared {kind} runtime ({model}): {output}", file=sys.stderr)
        subprocess.run(command, cwd=root, env=env, check=True)
        name = output.name if kind == "library" else ("pil.exe" if os.name == "nt" else "pil")
        built = root / "target" / profile / name
        if not built.is_file():
            raise ValueError(f"Build did not produce {built}")
        if built != output:
            shutil.copy2(built, output)
        stamp = stamp_path(root, output)
        stamp.parent.mkdir(parents=True, exist_ok=True)
        stamp.write_text(json.dumps({"kind": kind, "forms_model": model, "inputs": inputs,
                                    "output": hashlib.sha256(output.read_bytes()).hexdigest()}) + "\n", encoding="utf-8")
        return output
    finally:
        marker.rmdir()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--engine", type=Path, required=True)
    parser.add_argument("--kind", choices=("cli", "library"), default="cli")
    parser.add_argument("--config", type=Path)
    parser.add_argument("--forms-model", choices=FORMS_MODELS)
    parser.add_argument("--check-only", action="store_true")
    parser.add_argument("--gui", action="store_true")
    args = parser.parse_args()
    try:
        git_status(args.root, gui=args.gui)
        ensure(args.root, args.engine, args.kind, check_only=args.check_only, gui=args.gui,
               forms_model=args.forms_model, config=args.config)
        return 0
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"PIL startup: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
