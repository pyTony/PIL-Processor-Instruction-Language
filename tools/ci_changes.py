#!/usr/bin/env python3
"""Conservative CI routing. Unclassified paths and unavailable diffs run all jobs."""
import argparse
import os
from pathlib import Path
import subprocess

MODULES = ("forms", "files", "core", "dos", "frontend", "web", "integration", "library", "backends", "delivery", "performance")
# Rebuilt and byte-compared by tests/ci/test_dine_probe.py in the selection job.
DINE_PROBE = {
    "programs/dine/probe.s", "programs/dine/build.sh",
    "programs/dine/DINE.COM", "images/probe.img",
}
# Only these reviewed frontend inputs bypass Rust/emulator verification.
FRONTEND = {
    "tools/pil_launcher.py", "tools/pil_launch_settings.py", "tools/pil_snapshots.py", "tools/PILlauncher.cmd",
    "tools/termux_web.py", "tools/termux_web.html", "tools/dos_terminal.py",
    "tools/pil_debugger.py", "tools/makeshortcut.py",
    "tools/makecpmshortcut.py", "tools/make_os_shortcuts.py",
    "tools/make_retro_shortcut.py",
    "tools/PILdos.sh", "tools/PILdos.vbs", "tools/PILdos.ico", "tools/PILdos.png",
    "tools/PILboot.sh", "tools/PILboot.vbs",
    "tools/PILcpm.ico", "tools/PILcpm.png",
    "tools/PILkolibri.ico", "tools/PILkolibri.png",
    "tools/PILlinux.ico", "tools/PILlinux.png",
    "pildos.conf.example",
}
# These only select/build/load the shared runtime; they do not implement CPU
# instructions. ABI and delivery checks still verify the produced launchers.
RUNTIME_LAUNCHERS = {
    "tools/runtime_startup.py", "tools/build_dine.py",
    "tools/compile-dos.cmd", "tools/compile-dos.sh", "tools/PILbuild.cmd",
    "tools/PILmedia.vbs", "tools/PILmedia.cmd", "tools/PILimages.cmd",
    "tools/PILclean.cmd", "tools/clean_runtime.py",
    "tools/freedos.cmd", "tools/pilc.cmd",
}
# Shared rendering and container import need DOS/container tests and integration,
# rather than the instruction oracles or generated CPU-backend comparisons.
DOS_SUPPORT = {
    "src/dine_window.rs", "src/dine_display.rs", "src/containers.rs",
    "tests/unit/containers.rs", "tests/unit/host_console.rs",
}


# The generator builds machine images with dos::load, decodes ISA descriptions
# and renders Rust through pil-cpu and pil-ir. Both checked-in tables live
# under pil-cpu. Keep this independent of the wider backend execution suite.
def affects_forms(path):
    return path.startswith(("crates/pil-cpu/", "crates/pil-ir/", "isa/")) or path in {
        "src/form_generator.rs", "src/dos.rs", "Cargo.toml", "Cargo.lock",
    }


def classify(paths):
    selected = set()
    for path in paths:
        if path.endswith(".md") or path == "docs/SHA256SUMS":
            continue  # Documentation is still checked in the always-running job.
        if affects_forms(path):
            selected.add("forms")
        if path in DINE_PROBE or path == "tests/ci/test_runtime_startup.py":
            continue  # Already executed by Check's always-running selection job.
        if path in {"tools/termux_web.html", "tools/termux_web.py", "tests/gui/test_termux_web.py"}:
            selected.add("web")
        elif path in RUNTIME_LAUNCHERS:
            selected.update(("frontend", "library", "delivery"))
        elif path in FRONTEND or path.startswith("tests/gui/"):
            selected.add("frontend")
            if path in {"tests/gui/test_export_runtime.py", "tests/gui/test_build_dine.py"}:
                selected.add("delivery")
        elif path in {"src/bin/pil-files.rs", "tests/integration/verify_containers.py", "tests/integration/verify_dos_probe.py", "programs/unhex.py"}:
            selected.add("files")
        elif path in {"benches/execution.rs", "tools/bench.sh", "tools/bench.ps1", "tools/compare.sh", "tools/compare.ps1"}:
            selected.add("performance")
        elif path in DOS_SUPPORT or path == "src/dos.rs" or path.startswith(("crates/pil-pc/", "crates/pil-bios/", "src/dos/", "src/host/", "tests/unit/dos", "programs/dos/")):
            selected.update(("dos", "frontend", "integration", "library"))
        elif path.startswith(("src/", "crates/", "isa/", "tests/unit/", "programs/")) or path in {"Cargo.toml", "Cargo.lock"}:
            selected.update(("core", "dos", "frontend", "integration", "library", "backends"))
        elif path.startswith("tools/bench") or path.startswith("tools/compare."):
            selected.update(("core", "performance"))
        elif path in {"tools/package.py", "tools/export_runtime.py", "tools/verify_runtime.py"} or path.startswith("tools/runtime_filter/"):
            selected.update(("frontend", "delivery"))
        elif path.startswith(("tools/", "tests/")) and path != "tools/ci_changes.py":
            # Other host scripts still get the conservative execution suite.
            selected.update(set(MODULES) - {"forms"})
        else:
            return set(MODULES)
    return selected


def changed_paths(event, env):
    if event == "pull_request":
        revision = f"{env['PR_BASE']}...{env['PR_HEAD']}"
    elif event == "workflow_dispatch" and env.get("BASE_REF"):
        # Used after GITHUB_TOKEN refresh pushes: compare the entire branch.
        revision = f"origin/{env['BASE_REF']}...HEAD"
    elif event == "push":
        revision = f"{env['BEFORE']}..{env['AFTER']}"
    else:
        raise ValueError("No change range: full validation")
    result = subprocess.run(
        ["git", "diff", "--name-only", "--no-renames", "-z", revision],
        check=True, stdout=subprocess.PIPE,
    )
    return result.stdout.decode("utf-8").rstrip("\0").split("\0") if result.stdout else []


def select(event, env):
    paths = changed_paths(event, env)
    # Only inspect .gitignore for a probe change. Other ignore edits still
    # trigger all modules, including when mixed with a fixture change.
    probe_ignore = ".gitignore" in paths and "images/probe.img" in paths
    if "Cargo.toml" not in paths and not probe_ignore:
        return classify(paths), False

    import tomllib
    def git(*args):
        return subprocess.check_output(["git", *args], text=True).strip()

    if event == "push":
        base, head = env["BEFORE"], env["AFTER"]
    else:
        if event == "pull_request":
            base, head = env["PR_BASE"], env["PR_HEAD"]
        else:
            base, head = f"origin/{env['BASE_REF']}", "HEAD"
        base = git("merge-base", base, head)

    if probe_ignore:
        before = git("show", f"{base}:.gitignore")
        after = git("show", f"{head}:.gitignore")
        rule = "\n/images/\n"
        if rule in before and after == before.replace(rule, "\n/images/*\n!/images/probe.img\n", 1):
            paths = [path for path in paths if path != ".gitignore"]
    if "Cargo.toml" not in paths:
        return classify(paths), False

    def version(ref):
        return tomllib.loads(git("show", f"{ref}:Cargo.toml"))["package"]["version"]
    if version(base) != version(head):
        return set(MODULES), True
    return classify(paths), False


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--full", action="store_true")
    args = parser.parse_args()
    try:
        selected, exhaustive = (set(MODULES), True) if args.full else select(os.environ["EVENT"], os.environ)
    except (KeyError, ValueError, UnicodeError, subprocess.CalledProcessError) as error:
        print(f"Cannot determine affected paths ({error}); running all modules")
        selected, exhaustive = set(MODULES), True
    lines = [f"{name}={str(name in selected).lower()}" for name in MODULES]
    lines.append(f"exhaustive={str(exhaustive).lower()}")
    print("\n".join(lines))
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
        output.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
