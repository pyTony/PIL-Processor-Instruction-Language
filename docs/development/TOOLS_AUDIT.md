# PIL tools audit

Keep the tools directory. The strongest candidate for archival is the
standalone BBC benchmark. Keep the shortcut generators available for now.
A single launcher replaces the routine desktop workflow, but those scripts
still support custom media and hosts without Tk.

## What to run on Windows

Open PIL Launcher from Start or run `PILlauncher` in a new terminal.
The command uses Python with Tk. Its working directory comes from the
checkout, so it works outside the repository. The Start entry and PATH
are local settings. Update both if the checkout moves.

| Command | Purpose and recommendation |
| --- | --- |
| `PILlauncher` | Preferred window for DOS, CP/M, KolibriOS, Linux, ReactOS, Windows 95, Retro and disk images. |
| `PILbuild` | Keep for runtime startup and build checks. |
| `PILclean --dry-run` | Keep for finding stale binaries and mismatched libraries. Review the preview before cleanup. Its PATH switches manage the release directory only. |
| `pilc` | Keep for compiling with the shared runtime on PATH. It passes force and does not copy the runtime. An older copy in a personal bin directory can shadow it. Check with `Get-Command pilc -All`. |
| `compile-dos` | Keep the separate build_dine workflow. It forwards arguments and preserves the caller's directory. |
| `freedos` | Keep for the Python terminal with COM1 support. It changes the caller's directory in cmd.exe. |
| `PILmedia.cmd` and `PILimages` | Keep for direct catalog and disk browser access. Use the extension for PILmedia to distinguish the VBS wrapper. |

In PowerShell use `compare.ps1` explicitly. The name `compare` resolves to
a PowerShell alias. Build, debug, benchmark and Mandelbrot scripts have
paired shell and PowerShell implementations for different hosts.

## Archive decisions

| Files | Evidence and action |
| --- | --- |
| `bench_bbc_mandel.py` | Archive candidate. No active caller found. It assumes a Windows release executable, a private drive layout, a fixed baseline and a MAND.BBC file missing from the inspected drive. Preserve it if that historical comparison is still needed. |
| `verify_dos_diagnostics.py` | Repair. The existing Windows release exited successfully for OUT to 0201h and 03C4h with and without the ignore switch. Line 18 expects both to stop. The 5555h probe stopped by default and exited with the switch. Update the device cases and rerun the later profiling and ROM checks before relying on this script. |
| `make_os_shortcuts.py`, `makecpmshortcut.py` | Keep. The window imports discovery helpers from both. Extract those helpers before retiring shortcut creation. The OS script also handles custom disk pairs and X11. |
| `makeshortcut.py`, `make_retro_shortcut.py`, PILboot, PILdos and PILmedia scripts | Keep for existing links, optional desktop integration and runtime delivery. DOS and Retro still use the Windows wrappers for startup checks. |
| `verify_install_env.py`, `test_bench_native_application.py`, `clean_runtime.py` | Keep. Synthetic installer verification, five benchmark tests and the cleanup self-test passed locally despite limited references. |
| `mcc/`, `native_android_proof.sh`, `verify_sst80386.py`, `verify_x11_window.py` | Keep as specialized guest, hardware comparison or platform workflows. No cross-platform execution was attempted. |
| `runtime_filter/`, export, package, CI, checks, fixture builders, remaining verification scripts and manifests | Keep. Workflow files, the runtime export list, tests and documentation refer to these tools. The Rust filter is built by export_runtime.py. |

## Scope

Reviewed the 116 tracked files under tools before adding the launcher.
Searched tracked code, workflows, tests and documentation by filename
and Python module name, then inspected low-reference scripts and the
Windows command resolution order. CI routing entries alone were excluded
as evidence of use. This was a dependency review with selected local checks.
External scripts and personal usage are outside the search. No repository
tools were archived or removed.
